import { useEffect, useRef } from "react";
import styles from "./DialogTabs.module.scss";

// Id of the tab for `value`, for the panel's aria-labelledby.
export function dialogTabId(panelId: string, value: string) {
  return `${panelId}-tab-${value}`;
}

export function DialogTabs<T extends string>({
  tabs,
  value,
  onChange,
  stretch,
  disabled,
  label,
  panelId,
}: {
  // `edited` marks a tab holding changes not yet applied.
  tabs: readonly { value: T; label: string; edited?: boolean }[];
  value: T;
  onChange: (value: T) => void;
  // Tabs share the full width equally (settings-editor style).
  stretch?: boolean;
  disabled?: boolean;
  // Accessible name of the tab list.
  label?: string;
  // Id of the element holding the selected tab's content.
  panelId?: string;
}) {
  const listRef = useRef<HTMLDivElement>(null);
  const at = tabs.findIndex((tab) => tab.value === value);

  // Focus goes along: what had it may be in the panel that goes away.
  function select(next: number) {
    const wrapped = (next + tabs.length) % tabs.length;
    onChange(tabs[wrapped].value);
    listRef.current
      ?.querySelectorAll<HTMLElement>('[role="tab"]')
      [wrapped]?.focus();
  }

  // Ctrl+Tab and Ctrl+Shift+Tab, from anywhere in the dialog.
  useEffect(() => {
    const dialog = listRef.current?.closest<HTMLElement>('[role="dialog"]');
    if (!dialog || disabled) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Tab" || !e.ctrlKey || e.altKey || e.metaKey) return;
      e.preventDefault();
      select(at + (e.shiftKey ? -1 : 1));
    };
    dialog.addEventListener("keydown", onKeyDown);
    return () => dialog.removeEventListener("keydown", onKeyDown);
  });

  return (
    <div
      ref={listRef}
      role="tablist"
      aria-label={label}
      className={stretch ? styles.tabBarStretch : styles.tabBar}
      onKeyDown={(e) => {
        // Left/Right (wrapping) and Home/End move to a tab and select it,
        // while a tab has focus.
        if (
          disabled ||
          (e.target as HTMLElement).getAttribute("role") !== "tab"
        )
          return;
        const next =
          e.key === "ArrowRight"
            ? at + 1
            : e.key === "ArrowLeft"
              ? at - 1
              : e.key === "Home"
                ? 0
                : e.key === "End"
                  ? tabs.length - 1
                  : null;
        if (next === null) return;
        e.preventDefault();
        select(next);
      }}
    >
      {tabs.map((tab) => (
        <button
          key={tab.value}
          id={panelId ? dialogTabId(panelId, tab.value) : undefined}
          type="button"
          role="tab"
          // Tab goes on to the panel; the arrows reach the other tabs.
          tabIndex={tab.value === value ? 0 : -1}
          aria-selected={tab.value === value}
          aria-controls={panelId}
          className={tab.value === value ? styles.tabActive : styles.tab}
          onClick={() => onChange(tab.value)}
          disabled={disabled}
        >
          {tab.label}
          {tab.edited && (
            <span className={styles.edited} title="Changes not applied yet">
              <span className="sr-only">, changes not applied yet</span>
            </span>
          )}
        </button>
      ))}
    </div>
  );
}
