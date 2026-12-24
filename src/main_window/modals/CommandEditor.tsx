import * as Dialog from "@radix-ui/react-dialog";
import { useState } from "react";

import {
  commands,
  type PaneHandle,
  type UserCommandEntry,
} from "../../lib/bindings";
import { safe } from "../../lib/ipc";
import { PreferencesState } from "../../lib/preferences";
import { MainWindowState } from "../types";
import styles from "./CommandEditor.module.scss";
import {
  DialogBody,
  DialogError,
  DialogFooter,
  DialogHeader,
  DialogShell,
  DialogSubmitButton,
  useAsyncAction,
} from "./primitives";
import { CommandForm } from "./userCommands/CommandForm";
import { isOffered } from "./userCommands/offered";
import { complete, follow } from "./userCommands/template";
import { TemplateReference } from "./userCommands/TemplateReference";
import { saveCommand } from "./userCommands/useCommandList";
import { usePreviews } from "./userCommands/usePreviews";

const preventAutoFocus = (e: Event) => e.preventDefault();

/// One user command, new or changed from the palette.
export default function CommandEditor({
  index,
  command,
  paneHandle,
  preferences,
  state,
}: {
  index: number | null;
  command: UserCommandEntry;
  paneHandle: PaneHandle;
  preferences: PreferencesState | null;
  state: MainWindowState | null;
}) {
  const [draft, setDraft] = useState(() => complete(command));
  const [shortcutAsked, setShortcutAsked] = useState(false);
  const previews = usePreviews(paneHandle, [draft.run]);
  const preview = previews?.of.get(draft.run);

  const {
    run: save,
    pending,
    error,
  } = useAsyncAction(() => {
    const list = preferences?.user_commands ?? [];
    // It may have moved since the dialog opened; one that is gone is
    // saved as new.
    const at = index === null ? null : follow(list, index, command);
    return saveCommand(list, at, draft);
  });
  const canSave = !!draft.run.trim() && !shortcutAsked && !pending;

  const submit = async () => {
    if (canSave && (await save())) safe(commands.closeModal());
  };

  return (
    <Dialog.Content
      className={styles.content}
      onCloseAutoFocus={preventAutoFocus}
    >
      <DialogShell
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        onSave={() => void submit()}
      >
        <DialogHeader title={index === null ? "New Command" : "Edit Command"} />
        <DialogBody>
          <CommandForm
            value={draft}
            index={index}
            onChange={(next) => setDraft(complete(next))}
            onShortcutAsked={setShortcutAsked}
            preferences={preferences}
            paneHandle={paneHandle}
            preview={preview}
            target={previews?.target}
            offeredHere={isOffered(draft, state)}
            autoFocus={index === null ? "title" : "run"}
          />
          <TemplateReference />
          <DialogError error={error} />
        </DialogBody>
        <DialogFooter onCancel={() => safe(commands.closeModal())}>
          <button
            type="button"
            disabled={!canSave || !preview || !!preview.problem}
            onClick={async () => {
              if (await save())
                safe(commands.runCommandEntry(paneHandle, draft));
            }}
          >
            Save and Run
          </button>
          <DialogSubmitButton pending={pending} disabled={!canSave}>
            Save
          </DialogSubmitButton>
        </DialogFooter>
      </DialogShell>
    </Dialog.Content>
  );
}
