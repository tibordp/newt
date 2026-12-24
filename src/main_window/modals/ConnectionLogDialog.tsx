import { useEffect, useRef } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { safe } from "../../lib/ipc";
import type { MainWindowState } from "../types";
import styles from "./ConnectionLogDialog.module.scss";
import { commands } from "../../lib/bindings";
import { DialogShell, DialogHeader, DialogFooter } from "./primitives";
import { useConnectionLog } from "../useConnectionLog";

const preventAutoFocus = (e: Event) => e.preventDefault();

export default function ConnectionLogContent({
  state,
}: {
  state: MainWindowState | null;
}) {
  const ref = useRef<HTMLPreElement>(null);
  const log = useConnectionLog(
    state?.connection_status.log ?? { generation: 0, end: 0 },
  );

  useEffect(() => {
    if (ref.current) {
      ref.current.scrollTop = ref.current.scrollHeight;
    }
  }, [log.length]);

  return (
    <Dialog.Content
      className={styles.content}
      onCloseAutoFocus={preventAutoFocus}
    >
      <DialogShell>
        <DialogHeader title="Connection Log" />
        <pre
          className={`${styles.log} selectable`}
          ref={ref}
          role="log"
          aria-label="Connection log"
        >
          {log.length > 0 ? log.join("\n") : "(no log entries)"}
        </pre>
        <DialogFooter>
          <button
            type="button"
            onClick={() => safe(commands.closeModal())}
            autoFocus
          >
            Close
          </button>
        </DialogFooter>
      </DialogShell>
    </Dialog.Content>
  );
}
