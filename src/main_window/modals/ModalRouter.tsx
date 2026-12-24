import { useCallback } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { safe } from "../../lib/ipc";
import { MainWindowState } from "../types";
import { PreferencesState } from "../../lib/preferences";
import BatchRenameContent from "./BatchRename";
import CommandEditorContent from "./CommandEditor";
import CommandPaletteContent from "./CommandPalette";
import ConnectionLogContent from "./ConnectionLogDialog";
import HotPathsContent from "./HotPaths";
import QuickConnectContent from "./QuickConnect";
import QuickOpenContent from "./QuickOpen";
import SelectWslDistroContent from "./SelectWslDistro";
import SettingsEditorContent from "./SettingsEditor";
import ThirdPartyNoticesContent from "./ThirdPartyNotices";
import { ModalContent } from "./ModalContent";
import dialogStyles from "./Dialog.module.scss";
import { commands } from "../../lib/bindings";

const preventAutoFocus = (e: Event) => e.preventDefault();

// Anchored per-pane (rendered inline by Pane via Radix DropdownMenu, with
// their own dismissal behavior), so not routed here.
const EXCLUDED_MODAL_TYPES = ["select_vfs", "history_navigator", "sort_menu"];

export default function ModalRouter({
  state,
  preferences,
}: {
  state: MainWindowState | null;
  preferences: PreferencesState | null;
}) {
  const modalType = state?.modal?.type;
  const isOpen = !!modalType && !EXCLUDED_MODAL_TYPES.includes(modalType);

  const closeModal = useCallback(() => safe(commands.closeModal()), []);

  function renderContent() {
    switch (modalType) {
      // The frontend bundle is platform-independent (built once for all
      // targets); off-Windows this modal is simply never opened.
      case "select_wsl_distro":
        return (
          <SelectWslDistroContent distros={state?.modal?.data?.distros ?? []} />
        );
      case "command_palette":
        return (
          <CommandPaletteContent
            preferences={preferences}
            state={state}
            categoryFilter={state?.modal?.data?.category_filter}
          />
        );
      case "command_editor":
        return state?.modal?.type === "command_editor" ? (
          <CommandEditorContent
            {...state.modal.data}
            paneHandle={state.modal.context.pane_handle ?? 0}
            preferences={preferences}
            state={state}
          />
        ) : null;
      case "hot_paths":
        return <HotPathsContent state={state} />;
      case "batch_rename":
        return state?.modal?.type === "batch_rename" ? (
          <BatchRenameContent data={state.modal.data} />
        ) : null;
      case "quick_open":
        return (
          <QuickOpenContent
            rootDisplay={state?.modal?.data?.root_display ?? ""}
            update={state?.modal?.data?.update ?? null}
          />
        );
      case "quick_connect":
        return (
          <QuickConnectContent
            connections={state?.modal?.data?.connections ?? []}
            recentConnections={state?.modal?.data?.recent_connections ?? []}
            problem={state?.modal?.data?.problem ?? null}
            state={state}
          />
        );
      case "settings":
        return (
          <SettingsEditorContent
            preferences={preferences}
            canReveal={state?.modal?.data?.can_reveal ?? false}
            association={state?.modal?.data?.association ?? null}
            query={state?.modal?.data?.query ?? null}
            paneHandle={state?.modal?.context?.pane_handle ?? null}
            state={state}
          />
        );
      case "connection_log":
        return <ConnectionLogContent state={state} />;
      case "third_party_notices":
        return <ThirdPartyNoticesContent />;
      // Anchored top-right where a browser's bookmark popover lives; the
      // shared ModalContent body, only the placement differs.
      case "bookmark_added":
        return (
          <Dialog.Content
            className={dialogStyles.dialogContentTopRight}
            onCloseAutoFocus={preventAutoFocus}
          >
            <ModalContent state={state?.modal ?? null} />
          </Dialog.Content>
        );
      default:
        return (
          <Dialog.Content
            className={dialogStyles.dialogContent}
            onCloseAutoFocus={preventAutoFocus}
          >
            <ModalContent
              state={state?.modal ?? null}
              mountLog={state?.mount_log}
            />
          </Dialog.Content>
        );
    }
  }

  return (
    <Dialog.Root
      open={isOpen}
      onOpenChange={(open) => {
        if (!open) closeModal();
      }}
    >
      <Dialog.Portal>{renderContent()}</Dialog.Portal>
    </Dialog.Root>
  );
}
