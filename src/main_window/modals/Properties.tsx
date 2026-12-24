import { useId, useState, useMemo } from "react";
import {
  commands,
  type FolderSizeSummary,
  type FsStats,
  type PropertyPatchOp,
  type SharedTime,
  type UserGroup,
} from "../../lib/bindings";
import { VOLUME_KIND_LABELS } from "../utils";
import { safe } from "../../lib/ipc";
import { dateTimeInput, type DateTimeInput } from "../../lib/datetimeInput";
import { formatDateTime } from "../../lib/datetime";
import { usePreferences } from "../../lib/preferences";
import { useLocale } from "../../lib/locale";
import { formatBytes, useSizeUnits } from "../../lib/size";
import type { SizeUnits } from "../../lib/bindings";
import { CommonDialogProps, ModalDataOf } from "./ModalContent";
import { PropertySheetSection } from "./PropertySheetSection";
import {
  DialogShell,
  DialogHeader,
  DialogBody,
  DialogFooter,
  DialogSubmitButton,
} from "./primitives";
import styles from "./Properties.module.scss";
import { visibleName } from "../../lib/bidi";
import { modeToApply } from "./permissions";
import { parseUserGroup, readField } from "./propertyFields";

type PropertiesProps = CommonDialogProps & ModalDataOf<"properties">;

const MIXED = "(mixed)";

function formatUserGroup(ug: UserGroup | null, isSingle: boolean): string {
  if (!ug) return isSingle ? "-" : MIXED;
  return userGroupText(ug);
}

const userGroupText = (ug: UserGroup) => ug.name ?? String(ug.id);

/// Prefixed size followed by the exact byte count, with a `+` when it is a
/// lower bound.
function formatSize(
  bytes: number | null,
  units: SizeUnits,
  locale?: string,
  atLeast = false,
): string {
  if (bytes == null) return "-";
  const more = atLeast ? "+" : "";
  if (bytes < 1000) return `${bytes.toLocaleString(locale)}${more} bytes`;
  return `${formatBytes(bytes, units, locale)}${more} (${bytes.toLocaleString(locale)} bytes)`;
}

const PERM_CLASSES = ["Owner", "Group", "Other"];

// Permission bit positions
const PERM_BITS = [
  { label: "Read", bits: [0o400, 0o040, 0o004] },
  { label: "Write", bits: [0o200, 0o020, 0o002] },
  { label: "Execute", bits: [0o100, 0o010, 0o001] },
];

const SPECIAL_BITS = [
  { label: "Set UID", bit: 0o4000 },
  { label: "Set GID", bit: 0o2000 },
  { label: "Sticky", bit: 0o1000 },
];

// Tri-state: a bit can be "set", "clear", or "indeterminate" (mixed).
// We track this with two masks: modeSet (bits forced ON) and modeClear (bits forced OFF).
// A bit in neither mask is indeterminate.
type TriState = "checked" | "unchecked" | "indeterminate";

function getBitState(
  modeSet: number,
  modeClear: number,
  bit: number,
): TriState {
  if (modeSet & bit) return "checked";
  if (modeClear & bit) return "unchecked";
  return "indeterminate";
}

function cycleBit(
  modeSet: number,
  modeClear: number,
  bit: number,
): [number, number] {
  // Cycle: checked → unchecked → indeterminate → checked.
  const state = getBitState(modeSet, modeClear, bit);
  if (state === "checked") {
    return [modeSet & ~bit, modeClear | bit];
  } else if (state === "unchecked") {
    return [modeSet & ~bit, modeClear & ~bit];
  } else {
    return [modeSet | bit, modeClear & ~bit];
  }
}

function TriStateCheckbox({
  state,
  onChange,
  label,
}: {
  state: TriState;
  onChange: () => void;
  label?: string;
}) {
  return (
    <input
      type="checkbox"
      aria-label={label}
      checked={state === "checked"}
      ref={(el) => {
        if (el) el.indeterminate = state === "indeterminate";
      }}
      onChange={onChange}
    />
  );
}

function PermissionEditor({
  modeSet,
  modeClear,
  onChange,
  labelledBy,
}: {
  modeSet: number;
  modeClear: number;
  onChange: (modeSet: number, modeClear: number) => void;
  labelledBy: string;
}) {
  const toggle = (bit: number) => {
    const [s, c] = cycleBit(modeSet, modeClear, bit);
    onChange(s, c);
  };

  return (
    <div className={styles.permGrid} role="group" aria-labelledby={labelledBy}>
      <div className={styles.permHeader}></div>
      {PERM_CLASSES.map((cls) => (
        <div key={cls} className={styles.permHeader}>
          {cls}
        </div>
      ))}
      {PERM_BITS.map(({ label, bits }) => (
        <div key={label} className={styles.permRow}>
          <div className={styles.permLabel}>{label}</div>
          {bits.map((bit, i) => (
            <div key={bit} className={styles.permCell}>
              <TriStateCheckbox
                state={getBitState(modeSet, modeClear, bit)}
                onChange={() => toggle(bit)}
                label={`${PERM_CLASSES[i]} ${label.toLowerCase()}`}
              />
            </div>
          ))}
        </div>
      ))}
      <div className={styles.specialBits}>
        {SPECIAL_BITS.map(({ label, bit }) => (
          <label key={bit} className={styles.specialBitLabel}>
            <TriStateCheckbox
              state={getBitState(modeSet, modeClear, bit)}
              onChange={() => toggle(bit)}
            />
            {label}
          </label>
        ))}
      </div>
    </div>
  );
}

function EditField({
  label,
  shown,
  edit,
  invalid,
  mixed,
  onChange,
  children,
}: {
  label: string;
  shown: string;
  edit: string | null;
  invalid: boolean;
  mixed: boolean;
  onChange: (text: string) => void;
  children?: React.ReactNode;
}) {
  const id = useId();
  return (
    <div className={styles.editRow}>
      <label htmlFor={id}>{label}</label>
      <input
        id={id}
        type="text"
        value={edit ?? shown}
        placeholder={mixed ? MIXED : undefined}
        aria-invalid={invalid}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
      />
      {children}
    </div>
  );
}

type TimeField = "modified" | "accessed" | "created";
const TIME_LABELS: Record<TimeField, string> = {
  modified: "Modified",
  accessed: "Accessed",
  created: "Created",
};

const timeText = (time: SharedTime | null, input: DateTimeInput) =>
  time && time !== "mixed" ? input.format(time.same) : "";

function InfoRow({ label, value }: { label: string; value: React.ReactNode }) {
  return (
    <div className={styles.infoRow}>
      <dt>{label}</dt>
      <dd className="selectable">{value}</dd>
    </div>
  );
}

function FolderSizeRows({
  summary,
  units,
  locale,
}: {
  summary: FolderSizeSummary;
  units: SizeUnits;
  locale?: string;
}) {
  const { size, allocated, files, folders, complete, unreadable, running } =
    summary;
  const count = (n: number, one: string, many: string) =>
    `${n.toLocaleString(locale)} ${n === 1 ? one : many}`;
  const atLeast = !complete || unreadable > 0;
  const shown = (value: string) => (
    <span className={complete ? undefined : styles.partialValue}>{value}</span>
  );
  return (
    <>
      <InfoRow
        label="Size"
        value={
          size == null ? (
            <span className={styles.notCalculated}>Not calculated</span>
          ) : (
            shown(formatSize(size, units, locale, atLeast))
          )
        }
      />
      {allocated != null && (
        <InfoRow
          label="Size on disk"
          value={shown(formatSize(allocated, units, locale, atLeast))}
        />
      )}
      {size != null && (
        <InfoRow
          label="Contains"
          value={
            <>
              {shown(
                `${count(files, "file", "files")}, ${count(folders, "folder", "folders")}`,
              )}
              {unreadable > 0 && (
                <div className={styles.unreadable}>
                  {count(unreadable, "folder", "folders")} could not be read
                </div>
              )}
            </>
          }
        />
      )}
      {summary.can_calculate && (
        <InfoRow
          label=""
          value={
            <button
              type="button"
              // WebKit on a Mac only tabs to a button with a tabindex.
              tabIndex={0}
              className={styles.calculate}
              aria-disabled={running}
              onClick={() => {
                if (!running) safe(commands.calculateFolderSize());
              }}
            >
              {running
                ? "Calculating\u2026"
                : size == null
                  ? "Calculate Size"
                  : "Recalculate Size"}
            </button>
          }
        />
      )}
    </>
  );
}

// Volume classification + space, shown for volume-root properties.
function VolumeSection({
  fsStats,
  units,
  locale,
}: {
  fsStats: FsStats;
  units: SizeUnits;
  locale?: string;
}) {
  const volume = fsStats.volume;
  const used = fsStats.total_bytes - fsStats.free_bytes;
  return (
    <dl className={styles.infoList}>
      {volume && (
        <InfoRow
          label="Volume type"
          value={VOLUME_KIND_LABELS[volume.kind] ?? volume.kind}
        />
      )}
      {volume?.fs_type && (
        <InfoRow label="File system" value={volume.fs_type} />
      )}
      {volume?.label && <InfoRow label="Volume label" value={volume.label} />}
      {volume?.target && <InfoRow label="Target" value={volume.target} />}
      <InfoRow
        label="Capacity"
        value={formatSize(fsStats.total_bytes, units, locale)}
      />
      <InfoRow label="Used" value={formatSize(used, units, locale)} />
      <InfoRow
        label="Free"
        value={formatSize(fsStats.available_bytes, units, locale)}
      />
    </dl>
  );
}

export default function Properties({
  paths,
  name,
  size,
  allocated_size,
  folder_size,
  hard_links,
  inode,
  device_id,
  is_dir,
  symlink,
  can_set_metadata,
  mode_set: initialModeSet,
  mode_clear: initialModeClear,
  has_mode,
  owner,
  group,
  can_set_owner_by_name,
  modified,
  accessed,
  created,
  can_set_created,
  changed,
  sheet,
  fs_stats,
  cancel,
  context,
}: PropertiesProps) {
  const [modeSet, setModeSet] = useState(initialModeSet);
  const [modeClear, setModeClear] = useState(initialModeClear);
  const [recursive, setRecursive] = useState(false);
  const [crossMountPoints, setCrossMountPoints] = useState(false);
  const [sheetOps, setSheetOps] = useState<PropertyPatchOp[]>([]);
  const [ownerEdit, setOwnerEdit] = useState<string | null>(null);
  const [groupEdit, setGroupEdit] = useState<string | null>(null);
  const [timeEdits, setTimeEdits] = useState<Record<TimeField, string | null>>({
    modified: null,
    accessed: null,
    created: null,
  });
  const preferences = usePreferences();
  const locale = useLocale();
  const units = useSizeUnits();
  const dateFormat = preferences?.settings?.appearance?.date_format;
  const timeFormat = preferences?.settings?.appearance?.time_format;
  const isSingle = paths.length === 1;
  const permHeaderId = useId();
  const ownershipHeaderId = useId();
  const timesHeaderId = useId();
  const hasDirs = is_dir || paths.length > 1;

  const octalDisplay = useMemo(() => {
    // Show definite bits; indeterminate bits shown as "?"
    const chars = [];
    for (const shift of [9, 6, 3, 0]) {
      const set = (modeSet >> shift) & 0o7;
      const clear = (modeClear >> shift) & 0o7;
      if ((set | clear) === 0o7) {
        // All bits determined
        chars.push(set.toString(8));
      } else {
        chars.push("?");
      }
    }
    return chars.join("");
  }, [modeSet, modeClear]);

  const canEditMode = can_set_metadata && has_mode;
  const times = { modified, accessed, created };
  const timeFields = (Object.keys(TIME_LABELS) as TimeField[]).filter(
    (field) => times[field] !== null,
  );
  const editableTimes = timeFields.filter(
    (field) => can_set_metadata && (field !== "created" || can_set_created),
  );
  const canEdit = canEditMode || editableTimes.length > 0;

  const timeInput = useMemo(
    () => dateTimeInput(dateFormat, timeFormat, locale),
    [dateFormat, timeFormat, locale],
  );
  const ownerText = owner ? userGroupText(owner) : "";
  const groupText = group ? userGroupText(group) : "";
  const parseOwner = (text: string) =>
    parseUserGroup(text, can_set_owner_by_name);
  const newOwner = readField(ownerEdit, ownerText, recursive, parseOwner);
  const newGroup = readField(groupEdit, groupText, recursive, parseOwner);
  const readTime = (field: TimeField) =>
    readField(
      timeEdits[field],
      timeText(times[field], timeInput),
      recursive,
      timeInput.parse,
    );
  const newTimes = {
    modified: readTime("modified"),
    accessed: readTime("accessed"),
    created: readTime("created"),
  };

  const ownershipInvalid = newOwner.invalid || newGroup.invalid;
  const timesInvalid = timeFields.some((field) => newTimes[field].invalid);
  const otherEdits =
    newOwner.value !== null ||
    newGroup.value !== null ||
    timeFields.some((field) => newTimes[field].value !== null) ||
    sheetOps.length > 0;
  const modeChanged =
    modeSet !== initialModeSet || modeClear !== initialModeClear;
  const canApply =
    !ownershipInvalid &&
    !timesInvalid &&
    (modeChanged || otherEdits || (recursive && canEditMode));

  function onApply() {
    const mode = canEditMode
      ? modeToApply(
          { set: initialModeSet, clear: initialModeClear },
          { set: modeSet, clear: modeClear },
          { recursive, otherEdits },
        )
      : { set: 0, clear: 0 };
    safe(
      commands.changeProperties(
        context?.pane_handle ?? null,
        paths,
        {
          mode_set: mode.set,
          mode_clear: mode.clear,
          owner: newOwner.value,
          group: newGroup.value,
          modified: newTimes.modified.value,
          accessed: newTimes.accessed.value,
          created: newTimes.created.value,
          sheet: { ops: sheetOps },
        },
        recursive,
        crossMountPoints,
      ),
    );
  }

  const showTime = (time: SharedTime | null) =>
    time && time !== "mixed"
      ? formatDateTime(time.same, dateFormat, timeFormat, locale)
      : MIXED;

  const typeLabel = symlink ? "Symbolic link" : is_dir ? "Directory" : "File";

  const sheetEditable =
    sheet.status === "loaded" &&
    sheet.sheet.groups.some((g) => g.fields.some((f) => f.editable));
  const applyHint =
    sheet.status === "loaded" && sheetOps.length > 0
      ? sheet.sheet.apply_hint
      : null;

  return (
    <DialogShell
      onSubmit={(e) => {
        e.preventDefault();
        onApply();
      }}
    >
      <DialogHeader
        title={
          isSingle ? "Properties" : `Properties \u2014 ${visibleName(name)}`
        }
      />
      <DialogBody>
        <div className={canEdit ? styles.columns : undefined}>
          <div
            className={`${styles.infoSection} ${folder_size ? styles.withFolderSize : ""}`}
          >
            <dl className={styles.infoList}>
              {isSingle && <InfoRow label="Name" value={visibleName(name)} />}
              {isSingle && (
                <InfoRow
                  label="Type"
                  value={
                    <>
                      {typeLabel}
                      {symlink && (
                        <span className={styles.symlinkTarget}>
                          {" "}
                          &rarr;{" "}
                          {symlink === "unknown"
                            ? "target unknown"
                            : symlink.target}
                        </span>
                      )}
                    </>
                  }
                />
              )}
              {/* A volume-root dialog has no meaningful entry size —
                  the Volume section carries the numbers instead. */}
              {folder_size && (
                <FolderSizeRows
                  summary={folder_size}
                  units={units}
                  locale={locale}
                />
              )}
              {!folder_size && !(fs_stats && size == null) && (
                <InfoRow label="Size" value={formatSize(size, units, locale)} />
              )}
              {!folder_size && allocated_size != null && (
                <InfoRow
                  label="Size on disk"
                  value={formatSize(allocated_size, units, locale)}
                />
              )}
              {!canEditMode && (owner != null || !isSingle) && (
                <InfoRow
                  label="Owner"
                  value={formatUserGroup(owner, isSingle)}
                />
              )}
              {!canEditMode && (group != null || !isSingle) && (
                <InfoRow
                  label="Group"
                  value={formatUserGroup(group, isSingle)}
                />
              )}
            </dl>
            {(timeFields.length > editableTimes.length || changed != null) && (
              <dl className={styles.infoList}>
                {timeFields
                  .filter((field) => !editableTimes.includes(field))
                  .map((field) => (
                    <InfoRow
                      key={field}
                      label={TIME_LABELS[field]}
                      value={showTime(times[field])}
                    />
                  ))}
                {changed != null && (
                  <InfoRow label="Changed" value={showTime(changed)} />
                )}
              </dl>
            )}
            {(hard_links != null || inode != null || device_id != null) && (
              <dl className={styles.infoList}>
                {hard_links != null && (
                  <InfoRow label="Hard links" value={String(hard_links)} />
                )}
                {inode != null && (
                  <InfoRow label="Inode" value={String(inode)} />
                )}
                {device_id != null && (
                  <InfoRow label="Device" value={String(device_id)} />
                )}
              </dl>
            )}
            {fs_stats && (
              <VolumeSection fsStats={fs_stats} units={units} locale={locale} />
            )}
          </div>

          {canEdit && (
            <div className={styles.permSection}>
              {canEditMode && (
                <>
                  <div id={permHeaderId} className={styles.permSectionHeader}>
                    Permissions
                  </div>
                  <PermissionEditor
                    labelledBy={permHeaderId}
                    modeSet={modeSet}
                    modeClear={modeClear}
                    onChange={(s, c) => {
                      setModeSet(s);
                      setModeClear(c);
                    }}
                  />
                  <div className={styles.octalDisplay}>
                    <span className="sr-only">Octal mode </span>
                    <code className="selectable">{octalDisplay}</code>
                  </div>

                  <div
                    id={ownershipHeaderId}
                    className={styles.permSectionHeader}
                  >
                    Ownership
                  </div>
                  <div
                    className={styles.editGrid}
                    role="group"
                    aria-labelledby={ownershipHeaderId}
                  >
                    <EditField
                      label="Owner"
                      shown={ownerText}
                      edit={ownerEdit}
                      invalid={newOwner.invalid}
                      mixed={owner === null}
                      onChange={setOwnerEdit}
                    />
                    <EditField
                      label="Group"
                      shown={groupText}
                      edit={groupEdit}
                      invalid={newGroup.invalid}
                      mixed={group === null}
                      onChange={setGroupEdit}
                    />
                  </div>
                  {ownershipInvalid && (
                    <div className={styles.editNote} role="alert">
                      {can_set_owner_by_name
                        ? "Not a valid numeric ID"
                        : "Only numeric IDs can be set here"}
                    </div>
                  )}
                </>
              )}

              {editableTimes.length > 0 && (
                <>
                  <div id={timesHeaderId} className={styles.permSectionHeader}>
                    Times
                  </div>
                  <div
                    className={styles.editGrid}
                    role="group"
                    aria-labelledby={timesHeaderId}
                  >
                    {editableTimes.map((field) => {
                      const setText = (text: string) =>
                        setTimeEdits((edits) => ({ ...edits, [field]: text }));
                      const now = () => timeInput.format(Date.now());
                      return (
                        <EditField
                          key={field}
                          label={TIME_LABELS[field]}
                          shown={timeText(times[field], timeInput)}
                          edit={timeEdits[field]}
                          invalid={newTimes[field].invalid}
                          mixed={times[field] === "mixed"}
                          // WebKit's Tab passes over the button on a Mac.
                          onChange={(text) =>
                            setText(/^\s*now$/i.test(text) ? now() : text)
                          }
                        >
                          <button
                            type="button"
                            aria-label={`Set ${TIME_LABELS[field]} to now`}
                            onClick={() => setText(now())}
                          >
                            Now
                          </button>
                        </EditField>
                      );
                    })}
                  </div>
                  {timesInvalid && (
                    <div className={styles.editNote} role="alert">
                      Type a time like 2026-01-31 15:04, or “now”
                    </div>
                  )}
                </>
              )}
            </div>
          )}
        </div>

        <PropertySheetSection state={sheet} onOpsChange={setSheetOps} />
      </DialogBody>
      <DialogFooter
        onCancel={cancel}
        cancelLabel={canEdit || sheetEditable ? "Cancel" : "Close"}
        start={
          <>
            {hasDirs && (canEdit || sheetEditable) && (
              <label className={styles.recursiveLabel}>
                <input
                  type="checkbox"
                  checked={recursive}
                  onChange={(e) => setRecursive(e.target.checked)}
                />
                Apply recursively
              </label>
            )}
            {hasDirs && recursive && (canEdit || sheetEditable) && (
              <label className={styles.recursiveLabel}>
                <input
                  type="checkbox"
                  checked={crossMountPoints}
                  onChange={(e) => setCrossMountPoints(e.target.checked)}
                />
                Descend into mount points
              </label>
            )}
            {applyHint && <span className={styles.sheetHint}>{applyHint}</span>}
          </>
        }
      >
        {(canEdit || sheetEditable) && (
          <DialogSubmitButton disabled={!canApply} autoFocus>
            Apply
          </DialogSubmitButton>
        )}
      </DialogFooter>
    </DialogShell>
  );
}
