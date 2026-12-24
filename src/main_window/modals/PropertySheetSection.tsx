import { useId, useMemo, useState } from "react";
import {
  type PropertyField,
  type PropertyGrant,
  type PropertyGrantee,
  type PropertyGroup,
  type PropertyPatchOp,
  type PropertySheetState,
} from "../../lib/bindings";
import { useAfterGrace } from "../../lib/useAfterGrace";
import { nextFlag, readFlag } from "./propertyFields";
import { TriStateCheckbox } from "./TriStateCheckbox";
import styles from "./Properties.module.scss";

// Extended-properties section of the Properties dialog: renders a
// generically-typed sheet (pushed via ModalDataKind.Properties.sheet).
// All edit state here is ephemeral form state; the sheet itself comes from
// Rust.

type MapEditState = {
  edited: Record<string, string>;
  deleted: string[];
  added: { id: number; key: string; value: string }[];
};

const EMPTY_MAP_EDIT: MapEditState = { edited: {}, deleted: [], added: [] };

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
  const [mapEdits, setMapEdits] = useState<Record<string, MapEditState>>({});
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
      } else if (v.map) {
        const edit = mapEdits[field.key];
        if (!edit) continue;
        const set: Record<string, string> = {};
        for (const [key, value] of Object.entries(edit.edited)) {
          if (value !== v.map.entries[key]) set[key] = value;
        }
        for (const row of edit.added) {
          if (row.key.trim() !== "") set[row.key] = row.value;
        }
        if (Object.keys(set).length > 0 || edit.deleted.length > 0) {
          ops.push({
            key: field.key,
            op: { map_patch: { set, delete: edit.deleted } },
          });
        }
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
    mapEdits,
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
    mapEdits,
    setMapEdits,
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

/// The sheet other than its flags, and how reading it went.
export function PropertySheetSection({
  state,
  edits,
}: {
  state: PropertySheetState;
  edits: SheetEdits;
}) {
  const loading = useAfterGrace(state.status === "loading");
  if (loading) {
    return <div className={styles.sheetStatus}>Loading properties…</div>;
  }
  if (state.status === "failed") {
    return (
      <div className={`${styles.sheetStatus} selectable`}>
        Failed to load properties: {state.error}
      </div>
    );
  }
  if (state.status !== "loaded") return null;

  const { unreadable } = state.sheet;
  return (
    <>
      {edits.groups
        .filter((group) => !isFlags(group))
        .map((group) => (
          <div key={group.label}>
            <div className={styles.permSectionHeader}>{group.label}</div>
            {group.fields.map((field) => (
              <FieldEditor
                key={field.key}
                field={field}
                textEdits={edits.textEdits}
                setTextEdits={edits.setTextEdits}
                choiceEdits={edits.choiceEdits}
                setChoiceEdits={edits.setChoiceEdits}
                mapEdit={edits.mapEdits[field.key] ?? EMPTY_MAP_EDIT}
                setMapEdit={(s) =>
                  edits.setMapEdits((m) => ({ ...m, [field.key]: s }))
                }
                grantEdit={edits.grantEdits[field.key]}
                setGrantEdit={(g) =>
                  edits.setGrantEdits((m) => ({ ...m, [field.key]: g }))
                }
                allocRowId={edits.allocRowId}
              />
            ))}
          </div>
        ))}
      {unreadable > 0 && (
        <div className={styles.sheetStatus}>
          {unreadable === 1
            ? "The properties of 1 item could not be read"
            : `The properties of ${unreadable} items could not be read`}
        </div>
      )}
    </>
  );
}

function FieldEditor({
  field,
  textEdits,
  setTextEdits,
  choiceEdits,
  setChoiceEdits,
  mapEdit,
  setMapEdit,
  grantEdit,
  setGrantEdit,
  allocRowId,
}: {
  field: PropertyField;
  textEdits: Record<string, string>;
  setTextEdits: React.Dispatch<React.SetStateAction<Record<string, string>>>;
  choiceEdits: Record<string, string>;
  setChoiceEdits: React.Dispatch<React.SetStateAction<Record<string, string>>>;
  mapEdit: MapEditState;
  setMapEdit: (s: MapEditState) => void;
  grantEdit: PropertyGrant[] | undefined;
  setGrantEdit: (g: PropertyGrant[]) => void;
  allocRowId: () => number;
}) {
  const v = field.value;
  const labelId = useId();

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

  if (v.map) {
    const entries = Object.entries(v.map.entries);
    return (
      <FieldRow label={field.label} labelId={labelId} block>
        <div className={styles.mapGrid} role="group" aria-labelledby={labelId}>
          {entries.map(([key, value]) => {
            const deleted = mapEdit.deleted.includes(key);
            return (
              <div
                key={key}
                className={
                  deleted
                    ? `${styles.mapRow} ${styles.mapRowDeleted}`
                    : styles.mapRow
                }
              >
                <span className={`${styles.mapKey} selectable`}>{key}</span>
                <input
                  type="text"
                  aria-label={key}
                  value={mapEdit.edited[key] ?? value ?? ""}
                  placeholder={value === null ? "(mixed)" : undefined}
                  disabled={!field.editable || deleted}
                  autoComplete="off"
                  autoCorrect="off"
                  onChange={(e) => {
                    const edited = { ...mapEdit.edited };
                    // A mixed value edited back to empty = leave alone.
                    if (value === null && e.target.value === "") {
                      delete edited[key];
                    } else {
                      edited[key] = e.target.value;
                    }
                    setMapEdit({ ...mapEdit, edited });
                  }}
                />
                {field.editable && (
                  <button
                    type="button"
                    className={styles.sheetRowButton}
                    title={deleted ? `Restore ${key}` : `Remove ${key}`}
                    aria-label={deleted ? `Restore ${key}` : `Remove ${key}`}
                    onClick={() =>
                      setMapEdit({
                        ...mapEdit,
                        deleted: deleted
                          ? mapEdit.deleted.filter((k) => k !== key)
                          : [...mapEdit.deleted, key],
                      })
                    }
                  >
                    {deleted ? "↺" : "×"}
                  </button>
                )}
              </div>
            );
          })}
          {mapEdit.added.map((row) => (
            <div key={row.id} className={styles.mapRow}>
              <input
                type="text"
                value={row.key}
                placeholder="key"
                aria-label="New key"
                autoComplete="off"
                autoCorrect="off"
                onChange={(e) =>
                  setMapEdit({
                    ...mapEdit,
                    added: mapEdit.added.map((r) =>
                      r.id === row.id ? { ...r, key: e.target.value } : r,
                    ),
                  })
                }
              />
              <input
                type="text"
                value={row.value}
                placeholder="value"
                aria-label="New value"
                autoComplete="off"
                autoCorrect="off"
                onChange={(e) =>
                  setMapEdit({
                    ...mapEdit,
                    added: mapEdit.added.map((r) =>
                      r.id === row.id ? { ...r, value: e.target.value } : r,
                    ),
                  })
                }
              />
              <button
                type="button"
                className={styles.sheetRowButton}
                title="Remove entry"
                aria-label="Remove entry"
                onClick={() =>
                  setMapEdit({
                    ...mapEdit,
                    added: mapEdit.added.filter((r) => r.id !== row.id),
                  })
                }
              >
                {"×"}
              </button>
            </div>
          ))}
          {field.editable && (
            <button
              type="button"
              className={styles.sheetAddButton}
              onClick={() =>
                setMapEdit({
                  ...mapEdit,
                  added: [
                    ...mapEdit.added,
                    { id: allocRowId(), key: "", value: "" },
                  ],
                })
              }
            >
              Add entry
            </button>
          )}
        </div>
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
    <FieldRow label={field.label} labelId={labelId} block>
      <div className={styles.mapGrid} role="group" aria-labelledby={labelId}>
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
                <button
                  type="button"
                  className={styles.sheetRowButton}
                  title="Remove grant"
                  aria-label="Remove grant"
                  onClick={() => setGrantEdit(grants.filter((_, j) => j !== i))}
                >
                  {"×"}
                </button>
              </>
            ) : (
              <span className="selectable">
                {granteeLabel(grant.grantee)} — {grant.permission}
              </span>
            )}
          </div>
        ))}
        {field.editable && (
          <button
            type="button"
            className={styles.sheetAddButton}
            onClick={() =>
              setGrantEdit([
                ...grants,
                {
                  grantee: makeGrantee("user", ""),
                  permission: permission_choices[0] ?? "",
                },
              ])
            }
          >
            Add grant
          </button>
        )}
      </div>
    </FieldRow>
  );
}

function FieldRow({
  label,
  labelId,
  block,
  children,
}: {
  label: string;
  labelId?: string;
  block?: boolean;
  children: React.ReactNode;
}) {
  return (
    <div className={block ? styles.sheetFieldBlock : styles.sheetFieldRow}>
      <span id={labelId} className={styles.sheetFieldLabel}>
        {label}
      </span>
      {children}
    </div>
  );
}
