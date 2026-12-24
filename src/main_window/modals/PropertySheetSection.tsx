import { useId, useMemo, useRef, useState } from "react";
import {
  type PropertyField,
  type PropertyGrant,
  type PropertyGrantee,
  type PropertyGroup,
  type PropertyPatchOp,
  type PropertyRow,
  type PropertySheetState,
  type PropertyTag,
  type RowValue,
} from "../../lib/bindings";
import { visibleName } from "../../lib/bidi";
import { formatDateTime } from "../../lib/datetime";
import { useLocale } from "../../lib/locale";
import { usePreferences } from "../../lib/preferences";
import { formatBytes, useSizeUnits } from "../../lib/size";
import { useAfterGrace } from "../../lib/useAfterGrace";
import {
  commitDraft,
  type ListEditState,
  listPatch,
  nextFlag,
  readFlag,
  removeTag,
  setDraft,
  tagChips,
} from "./propertyFields";
import { IconAdd, IconClose, IconUndo } from "./primitives/icons";
import { TriStateCheckbox } from "./TriStateCheckbox";
import styles from "./Properties.module.scss";

// Extended-properties section of the Properties dialog: renders a
// generically-typed sheet (pushed via ModalDataKind.Properties.sheet).
// All edit state here is ephemeral form state; the sheet itself comes from
// Rust.

const EMPTY_LIST_EDIT: ListEditState = { edited: {}, deleted: [], added: [] };

function granteeIdentifier(g: PropertyGrantee): string {
  if (g.user) return g.user.id;
  if (g.group) return g.group.uri;
  return g.email.address;
}

function granteeKind(g: PropertyGrantee): "user" | "group" | "email" {
  if (g.user) return "user";
  if (g.group) return "group";
  return "email";
}

function makeGrantee(
  kind: "user" | "group" | "email",
  identifier: string,
): PropertyGrantee {
  if (kind === "user") return { user: { id: identifier, display_name: null } };
  if (kind === "group") return { group: { uri: identifier } };
  return { email: { address: identifier } };
}

function granteeLabel(g: PropertyGrantee): string {
  if (g.user?.display_name) {
    return `${g.user.display_name} (${g.user.id})`;
  }
  return granteeIdentifier(g);
}

function normalizeGrants(grants: PropertyGrant[]): PropertyGrant[] {
  return grants.filter((g) => granteeIdentifier(g.grantee).trim() !== "");
}

/// The edits to a sheet, and the patch they come to. A hook, as flags show
/// apart from the rest of the sheet.
export function useSheetEdits(state: PropertySheetState, recursive: boolean) {
  const [flagEdits, setFlagEdits] = useState<Record<string, boolean | null>>(
    {},
  );
  const [textEdits, setTextEdits] = useState<Record<string, string>>({});
  const [choiceEdits, setChoiceEdits] = useState<Record<string, string>>({});
  const [listEdits, setListEdits] = useState<Record<string, ListEditState>>({});
  const [grantEdits, setGrantEdits] = useState<Record<string, PropertyGrant[]>>(
    {},
  );
  const [nextRowId, setNextRowId] = useState(0);

  const groups = useMemo(
    () => (state.status === "loaded" ? state.sheet.groups : []),
    [state],
  );
  const fields = useMemo(() => groups.flatMap((g) => g.fields), [groups]);

  const ops = useMemo(() => {
    const ops: PropertyPatchOp[] = [];
    for (const field of fields) {
      if (!field.editable) continue;
      const v = field.value;
      if (v.flag) {
        const value = readFlag(flagEdits[field.key], v.flag.value, recursive);
        if (value !== null) {
          ops.push({ key: field.key, op: { set_flag: { value } } });
        }
      } else if (v.text || v.choice) {
        const original = (v.text ?? v.choice).value;
        const edits = v.text ? textEdits : choiceEdits;
        const edit = edits[field.key];
        if (edit !== undefined && edit !== original) {
          ops.push({ key: field.key, op: { set: { value: edit } } });
        }
      } else if (v.list || v.tags) {
        const edit = listEdits[field.key];
        const patch = edit && listPatch(v.list?.rows ?? [], edit);
        if (patch) ops.push({ key: field.key, op: { list_patch: patch } });
      } else if (v.grants) {
        const edit = grantEdits[field.key];
        if (edit === undefined) continue;
        const grants = normalizeGrants(edit);
        if (JSON.stringify(grants) !== JSON.stringify(v.grants.value ?? null)) {
          ops.push({ key: field.key, op: { replace_grants: { grants } } });
        }
      }
    }
    return ops;
  }, [
    fields,
    recursive,
    flagEdits,
    textEdits,
    choiceEdits,
    listEdits,
    grantEdits,
  ]);

  return {
    groups,
    ops,
    editable: fields.some((f) => f.editable),
    flagEdits,
    setFlagEdits,
    textEdits,
    setTextEdits,
    choiceEdits,
    setChoiceEdits,
    listEdits,
    setListEdits,
    grantEdits,
    setGrantEdits,
    allocRowId: () => {
      setNextRowId(nextRowId + 1);
      return nextRowId;
    },
  };
}

type SheetEdits = ReturnType<typeof useSheetEdits>;

const isFlags = (group: PropertyGroup) =>
  group.fields.every((f) => f.value.flag);

/// The sheet's flags, without those that are off and can't be turned on.
export function flagGroups(edits: SheetEdits): PropertyGroup[] {
  return edits.groups
    .filter(isFlags)
    .map((group) => ({
      ...group,
      fields: group.fields.filter(
        (f) => f.editable || f.value.flag?.value !== false,
      ),
    }))
    .filter((group) => group.fields.length > 0);
}

export function FlagGroup({
  group,
  edits,
}: {
  group: PropertyGroup;
  edits: SheetEdits;
}) {
  const headerId = useId();
  return (
    <>
      <div id={headerId} className={styles.permSectionHeader}>
        {group.label}
      </div>
      <div className={styles.flags} role="group" aria-labelledby={headerId}>
        {group.fields.map(({ key, label, value, editable }) => {
          const original = value.flag!.value;
          const edit = edits.flagEdits[key];
          const current = edit === undefined ? original : edit;
          return (
            <label key={key} className={styles.flag}>
              <TriStateCheckbox
                checked={current}
                disabled={!editable}
                onChange={() =>
                  edits.setFlagEdits((m) => ({
                    ...m,
                    [key]: nextFlag(original, current),
                  }))
                }
              />
              {label}
            </label>
          );
        })}
      </div>
    </>
  );
}

/// The tab of the field a patch is for; null for one beside the metadata
/// every file has.
export function tabOf(edits: SheetEdits, key: string): string | null {
  return (
    edits.groups.find((g) => g.fields.some((f) => f.key === key))?.tab ?? null
  );
}

/// How reading the sheet went, where there is something to say.
export function SheetProblem({ state }: { state: PropertySheetState }) {
  if (state.status === "failed") {
    return (
      <div className={`${styles.sheetStatus} selectable`}>
        Failed to load properties: {state.error}
      </div>
    );
  }
  const unreadable = state.status === "loaded" ? state.sheet.unreadable : 0;
  if (unreadable === 0) return null;
  return (
    <div className={styles.sheetStatus}>
      {unreadable === 1
        ? "The properties of 1 item could not be read"
        : `The properties of ${unreadable} items could not be read`}
    </div>
  );
}

const isShown = ({ value }: PropertyField) =>
  !value.list || value.list.rows.length > 0 || value.list.add !== null;

/// What the sheet says about the volume the path is the root of.
export const volumeRows = (edits: SheetEdits): PropertyRow[] =>
  edits.groups
    .flatMap((group) => group.fields)
    .find((field) => field.key === "volume")?.value.list?.rows ?? [];

/// What the sheet has for `tab`.
export function PropertySheetTab({
  tab,
  state,
  edits,
}: {
  tab: string;
  state: PropertySheetState;
  edits: SheetEdits;
}) {
  const loading = useAfterGrace(state.status === "loading");
  const groups = edits.groups
    .filter((group) => group.tab === tab)
    .map((group) => ({ ...group, fields: group.fields.filter(isShown) }))
    .filter((group) => group.fields.length > 0);
  return (
    <>
      {loading && <div className={styles.sheetStatus}>Loading properties…</div>}
      {state.status === "loaded" && groups.length === 0 && (
        <div className={styles.sheetStatus}>Nothing to show</div>
      )}
      {groups.map((group) => (
        <SheetGroup key={group.label} group={group} edits={edits} />
      ))}
      <SheetProblem state={state} />
    </>
  );
}

function SheetGroup({
  group,
  edits,
}: {
  group: PropertyGroup;
  edits: SheetEdits;
}) {
  const headerId = useId();
  // The group's label is the field's too, where that has none.
  const unlabelled = group.fields.find((f) => !f.label);
  return (
    <section className={styles.sheetGroup} aria-labelledby={headerId}>
      <div className={`${styles.permSectionHeader} ${styles.sheetHeader}`}>
        <span id={headerId}>{group.label}</span>
        {unlabelled && <AddButton field={unlabelled} edits={edits} />}
      </div>
      {group.fields.map((field) => (
        <FieldEditor
          key={field.key}
          field={field}
          headerId={headerId}
          edits={edits}
        />
      ))}
    </section>
  );
}

function IconButton({
  title,
  onClick,
  children,
  ...rest
}: {
  title: string;
  onClick: (e: React.MouseEvent<HTMLButtonElement>) => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      // WebKit on a Mac only tabs to a button with a tabindex.
      tabIndex={0}
      className={styles.iconButton}
      title={title}
      aria-label={title}
      onClick={onClick}
      {...rest}
    >
      {children}
    </button>
  );
}

const ADD_BUTTON = "data-add-row";

/// Adds a row to a list or a grant list; nothing for other fields.
function AddButton({
  field: { key, value, editable },
  edits,
}: {
  field: PropertyField;
  edits: SheetEdits;
}) {
  if (!editable) return null;
  if (value.list && value.list.add !== null) {
    return (
      <IconButton
        title="Add"
        {...{ [ADD_BUTTON]: true }}
        onClick={() => {
          const id = edits.allocRowId();
          edits.setListEdits((m) => {
            const edit = m[key] ?? EMPTY_LIST_EDIT;
            const added = [...edit.added, { id, key: "", value: "" }];
            return { ...m, [key]: { ...edit, added } };
          });
        }}
      >
        <IconAdd />
      </IconButton>
    );
  }
  const grants = value.grants && (edits.grantEdits[key] ?? value.grants.value);
  if (value.grants && grants) {
    const permission = value.grants.permission_choices[0] ?? "";
    const added = { grantee: makeGrantee("user", ""), permission };
    return (
      <IconButton
        title="Add"
        {...{ [ADD_BUTTON]: true }}
        onClick={() =>
          edits.setGrantEdits((m) => ({ ...m, [key]: [...grants, added] }))
        }
      >
        <IconAdd />
      </IconButton>
    );
  }
  return null;
}

/// Focus for when the row that had it goes away.
function focusAddButton(within: HTMLElement) {
  within
    .closest("section")
    ?.querySelector<HTMLElement>(`[${ADD_BUTTON}]`)
    ?.focus();
}

function FieldEditor({
  field,
  headerId,
  edits,
}: {
  field: PropertyField;
  /// Of the group's label, which stands in for a field without one.
  headerId: string;
  edits: SheetEdits;
}) {
  const { textEdits, setTextEdits, choiceEdits, setChoiceEdits } = edits;
  const listEdit = edits.listEdits[field.key] ?? EMPTY_LIST_EDIT;
  const setListEdit = (edit: ListEditState) =>
    edits.setListEdits((m) => ({ ...m, [field.key]: edit }));
  const grantEdit = edits.grantEdits[field.key];
  const setGrantEdit = (grants: PropertyGrant[]) =>
    edits.setGrantEdits((m) => ({ ...m, [field.key]: grants }));
  const v = field.value;
  const ownLabelId = useId();
  const labelId = field.label ? ownLabelId : headerId;
  const add = field.label && <AddButton field={field} edits={edits} />;

  if (v.text) {
    const original = v.text.value;
    const mixed = original === null && !field.write_only;
    if (!field.editable) {
      return (
        <FieldRow label={field.label}>
          <span className="selectable">{original ?? "(mixed)"}</span>
        </FieldRow>
      );
    }
    return (
      <FieldRow label={field.label} labelId={labelId}>
        <input
          type="text"
          aria-labelledby={labelId}
          className={styles.sheetTextInput}
          value={textEdits[field.key] ?? original ?? ""}
          placeholder={mixed ? "(mixed)" : undefined}
          autoComplete="off"
          autoCorrect="off"
          onChange={(e) => {
            const value = e.target.value;
            setTextEdits((m) => {
              // On a mixed original, an emptied input means "leave alone",
              // not "set to empty on all".
              if (mixed && value === "") {
                const rest = { ...m };
                delete rest[field.key];
                return rest;
              }
              return { ...m, [field.key]: value };
            });
          }}
        />
      </FieldRow>
    );
  }

  if (v.choice) {
    const original = v.choice.value;
    const unset = field.write_only
      ? "(keep current)"
      : original === null
        ? "(mixed)"
        : null;
    if (!field.editable) {
      return (
        <FieldRow label={field.label}>
          <span className="selectable">{original ?? "(mixed)"}</span>
        </FieldRow>
      );
    }
    return (
      <FieldRow label={field.label} labelId={labelId}>
        <select
          aria-labelledby={labelId}
          value={choiceEdits[field.key] ?? original ?? ""}
          onChange={(e) => {
            const value = e.target.value;
            setChoiceEdits((m) => {
              if (value === "") {
                const rest = { ...m };
                delete rest[field.key];
                return rest;
              }
              return { ...m, [field.key]: value };
            });
          }}
        >
          {unset !== null && <option value="">{unset}</option>}
          {v.choice.choices.map((c) => (
            <option key={c} value={c}>
              {c}
            </option>
          ))}
        </select>
      </FieldRow>
    );
  }

  if (v.tags) {
    return (
      <FieldRow label={field.label} labelId={labelId} block>
        <TagsEditor
          tags={v.tags.tags}
          labelId={labelId}
          edit={listEdit}
          setEdit={setListEdit}
          allocRowId={edits.allocRowId}
        />
      </FieldRow>
    );
  }

  if (v.list) {
    return (
      <FieldRow label={field.label} labelId={labelId} action={add} block>
        <ListEditor
          rows={v.list.rows}
          newName={v.list.add ?? undefined}
          editable={field.editable}
          labelId={labelId}
          edit={listEdit}
          setEdit={setListEdit}
        />
      </FieldRow>
    );
  }

  // A group is flags throughout, or has none.
  if (!v.grants) return null;
  const { permission_choices } = v.grants;
  const original = v.grants.value;
  const grants = grantEdit ?? original;

  if (grants === null || grants === undefined) {
    // Differing grant lists across the selection: the only available
    // action is an explicit whole-list replace.
    return (
      <FieldRow label={field.label} block>
        <div className={styles.mixedNote}>
          Selection has differing grants.
          {field.editable && (
            <button
              type="button"
              className={styles.sheetAddButton}
              onClick={() => setGrantEdit([])}
            >
              Replace grants on all…
            </button>
          )}
        </div>
      </FieldRow>
    );
  }

  return (
    <FieldRow label={field.label} labelId={labelId} action={add} block>
      <div className={styles.grants} role="group" aria-labelledby={labelId}>
        {grants.map((grant, i) => (
          <div key={i} className={styles.grantRow}>
            {field.editable ? (
              <>
                <select
                  aria-label="Grantee type"
                  value={granteeKind(grant.grantee)}
                  onChange={(e) =>
                    setGrantEdit(
                      grants.map((g, j) =>
                        j === i
                          ? {
                              ...g,
                              grantee: makeGrantee(
                                e.target.value as "user" | "group" | "email",
                                granteeIdentifier(g.grantee),
                              ),
                            }
                          : g,
                      ),
                    )
                  }
                >
                  <option value="user">User ID</option>
                  <option value="group">Group URI</option>
                  <option value="email">Email</option>
                </select>
                <input
                  type="text"
                  aria-label="Grantee"
                  value={granteeIdentifier(grant.grantee)}
                  autoComplete="off"
                  autoCorrect="off"
                  onChange={(e) =>
                    setGrantEdit(
                      grants.map((g, j) =>
                        j === i
                          ? {
                              ...g,
                              grantee: makeGrantee(
                                granteeKind(g.grantee),
                                e.target.value,
                              ),
                            }
                          : g,
                      ),
                    )
                  }
                />
                <select
                  aria-label="Permission"
                  value={grant.permission}
                  onChange={(e) =>
                    setGrantEdit(
                      grants.map((g, j) =>
                        j === i ? { ...g, permission: e.target.value } : g,
                      ),
                    )
                  }
                >
                  {/* Keep an out-of-vocabulary permission selectable. */}
                  {!permission_choices.includes(grant.permission) && (
                    <option value={grant.permission}>{grant.permission}</option>
                  )}
                  {permission_choices.map((p) => (
                    <option key={p} value={p}>
                      {p}
                    </option>
                  ))}
                </select>
                <IconButton
                  title="Remove"
                  onClick={(e) => {
                    focusAddButton(e.currentTarget);
                    setGrantEdit(grants.filter((_, j) => j !== i));
                  }}
                >
                  <IconClose />
                </IconButton>
              </>
            ) : (
              <span className="selectable">
                {granteeLabel(grant.grantee)} — {grant.permission}
              </span>
            )}
          </div>
        ))}
        {grants.length === 0 && <div className={styles.none}>None</div>}
      </div>
    </FieldRow>
  );
}

export function RowValueText({ value }: { value: RowValue }) {
  const { date_format, time_format } =
    usePreferences()?.settings?.appearance ?? {};
  const locale = useLocale();
  const units = useSizeUnits();
  if (value.text !== undefined) return visibleName(value.text);
  if (value.time !== undefined)
    return formatDateTime(value.time, date_format, time_format, locale);
  if (value.count !== undefined) return value.count.toLocaleString(locale);
  if (value.size !== undefined) return formatBytes(value.size, units, locale);
  const { head, size } = value.binary;
  return (
    <>
      {formatBytes(size, units, locale)}
      <span className={styles.hex}>
        {head.map((b) => b.toString(16).padStart(2, "0")).join(" ")}
        {size > head.length && " …"}
      </span>
    </>
  );
}

function ListEditor({
  rows,
  newName,
  editable,
  labelId,
  edit,
  setEdit,
}: {
  rows: PropertyRow[];
  newName?: string;
  editable: boolean;
  labelId: string;
  edit: ListEditState;
  setEdit: (s: ListEditState) => void;
}) {
  const setAdded = (id: number, change: { key?: string; value?: string }) =>
    setEdit({
      ...edit,
      added: edit.added.map((r) => (r.id === id ? { ...r, ...change } : r)),
    });
  return (
    <div className={styles.rows} role="group" aria-labelledby={labelId}>
      {rows.length === 0 && edit.added.length === 0 && (
        <div className={styles.none}>None</div>
      )}
      {rows.map((row) => {
        const deleted = edit.deleted.includes(row.key);
        const label = visibleName(row.label);
        return (
          <div
            key={row.key}
            className={deleted ? `${styles.row} ${styles.deleted}` : styles.row}
          >
            <span
              className={`${styles.rowName} selectable`}
              title={visibleName(row.key)}
            >
              {label}
            </span>
            {editable && row.editable ? (
              <input
                type="text"
                aria-label={label}
                value={edit.edited[row.key] ?? row.value?.text ?? ""}
                placeholder={row.value === null ? "(mixed)" : undefined}
                disabled={deleted}
                autoComplete="off"
                autoCorrect="off"
                onChange={(e) => {
                  const edited = { ...edit.edited };
                  // A mixed value edited back to empty = leave alone.
                  if (row.value === null && e.target.value === "") {
                    delete edited[row.key];
                  } else {
                    edited[row.key] = e.target.value;
                  }
                  setEdit({ ...edit, edited });
                }}
              />
            ) : (
              <span className={`${styles.rowValue} selectable`}>
                {row.value ? <RowValueText value={row.value} /> : "(mixed)"}
              </span>
            )}
            {editable && row.removable && (
              <IconButton
                title={deleted ? `Restore ${label}` : `Remove ${label}`}
                onClick={() =>
                  setEdit({
                    ...edit,
                    deleted: deleted
                      ? edit.deleted.filter((k) => k !== row.key)
                      : [...edit.deleted, row.key],
                  })
                }
              >
                {deleted ? <IconUndo /> : <IconClose />}
              </IconButton>
            )}
          </div>
        );
      })}
      {edit.added.map((row) => (
        <div key={row.id} className={styles.row}>
          <input
            type="text"
            autoFocus
            value={row.key}
            placeholder={newName}
            aria-label="New name"
            autoComplete="off"
            autoCorrect="off"
            onChange={(e) => setAdded(row.id, { key: e.target.value })}
          />
          <input
            type="text"
            value={row.value}
            placeholder="value"
            aria-label="New value"
            autoComplete="off"
            autoCorrect="off"
            onChange={(e) => setAdded(row.id, { value: e.target.value })}
          />
          <IconButton
            title="Remove"
            onClick={(e) => {
              focusAddButton(e.currentTarget);
              setEdit({
                ...edit,
                added: edit.added.filter((r) => r.id !== row.id),
              });
            }}
          >
            <IconClose />
          </IconButton>
        </div>
      ))}
    </div>
  );
}

function TagsEditor({
  tags,
  labelId,
  edit,
  setEdit,
  allocRowId,
}: {
  tags: PropertyTag[];
  labelId: string;
  edit: ListEditState;
  setEdit: (s: ListEditState) => void;
  allocRowId: () => number;
}) {
  const inputRef = useRef<HTMLInputElement>(null);
  const { chips, draft } = tagChips(tags, edit);

  function remove(name: string) {
    setEdit(removeTag(tags, edit, name));
    inputRef.current?.focus();
  }

  return (
    <div
      className={styles.tagField}
      role="group"
      aria-labelledby={labelId}
      onMouseDown={(e) => {
        // Its empty space is the text field's.
        if (e.target !== e.currentTarget) return;
        e.preventDefault();
        inputRef.current?.focus();
      }}
    >
      {chips.map((chip) => (
        <span
          key={chip.name}
          className={
            chip.on_all ? styles.tag : `${styles.tag} ${styles.onSome}`
          }
          title={chip.on_all ? undefined : "On some of the selection"}
        >
          <span
            className={styles.tagDot}
            data-color={chip.color ?? undefined}
          />
          <span className="selectable">{visibleName(chip.name)}</span>
          <IconButton
            title={`Remove ${visibleName(chip.name)}`}
            onClick={() => remove(chip.name)}
          >
            <IconClose />
          </IconButton>
        </span>
      ))}
      <input
        ref={inputRef}
        type="text"
        value={draft}
        placeholder="Add tag…"
        aria-label="Add tag"
        autoComplete="off"
        autoCorrect="off"
        onChange={(e) => setEdit(setDraft(edit, e.target.value))}
        onBlur={() => {
          if (draft) setEdit(commitDraft(edit, allocRowId()));
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if ((e.key === "Enter" || e.key === ",") && draft.trim()) {
            e.preventDefault();
            setEdit(commitDraft(edit, allocRowId()));
          } else if (e.key === "Backspace" && !draft && chips.length > 0) {
            e.preventDefault();
            remove(chips[chips.length - 1].name);
          }
        }}
      />
    </div>
  );
}

function FieldRow({
  label,
  labelId,
  action,
  block,
  children,
}: {
  label: string;
  labelId?: string;
  /// Beside the label.
  action?: React.ReactNode;
  block?: boolean;
  children: React.ReactNode;
}) {
  return (
    <div className={block ? styles.sheetFieldBlock : styles.sheetFieldRow}>
      {label && (
        <div className={styles.sheetFieldLabel}>
          <span id={labelId}>{label}</span>
          {action}
        </div>
      )}
      {children}
    </div>
  );
}
