import * as Popover from "@radix-ui/react-popover";
import { useEffect, useId, useMemo, useRef, useState } from "react";

import type { PaneHandle } from "../../../lib/bindings";
import { visibleName } from "../../../lib/bidi";
import styles from "./CommandForm.module.scss";
import {
  matchingValues,
  openTag,
  replacedRange,
  TEMPLATE_VALUES,
  TemplateValue,
  tokenize,
} from "./template";
import { usePreviews } from "./usePreviews";

/// The Command field: placeholders stand out, and typing `{{` offers what
/// can go in one.
export function CommandLineField({
  value,
  onChange,
  paneHandle,
  autoFocus,
  describedBy,
}: {
  value: string;
  onChange: (value: string) => void;
  paneHandle: PaneHandle;
  autoFocus?: boolean;
  describedBy?: string;
}) {
  const id = useId();
  const field = useRef<HTMLTextAreaElement>(null);
  const [offered, setOffered] = useState<TemplateValue[]>([]);
  const [at, setAt] = useState(0);
  const open = offered.length > 0;

  // A field focused as it appears has its caret before the text.
  useEffect(() => {
    if (autoFocus) field.current!.setSelectionRange(value.length, value.length);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const offer = (values: TemplateValue[]) => {
    setOffered(values);
    setAt(0);
  };

  const pick = (picked: TemplateValue) => {
    const input = field.current!;
    offer([]);
    input.focus();
    input.setSelectionRange(...replacedRange(value, input.selectionStart));
    // Goes through `onChange`, and can be undone like typing.
    document.execCommand("insertText", false, `{{ ${picked.insert} }}`);
  };

  return (
    <div>
      <div className={styles.labelRow}>
        <label htmlFor={id}>Command</label>
        <button
          type="button"
          className={styles.plainButton}
          // The field keeps the focus and the caret.
          onMouseDown={(e) => e.preventDefault()}
          onClick={() => {
            field.current!.focus();
            offer(open ? [] : TEMPLATE_VALUES);
          }}
        >
          Insert variable… <kbd>{"{{"}</kbd>
        </button>
      </div>
      <Popover.Root open={open} onOpenChange={() => offer([])}>
        <Popover.Anchor className={styles.commandLine}>
          <pre aria-hidden>
            {tokenize(value).map((token, i) => (
              <span key={i} className={styles[token.kind]}>
                {token.text}
              </span>
            ))}
            {"\n"}
          </pre>
          <textarea
            ref={field}
            id={id}
            value={value}
            autoFocus={autoFocus}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            role="combobox"
            aria-autocomplete="list"
            aria-expanded={open}
            aria-controls={`${id}-values`}
            aria-activedescendant={open ? `${id}-value-${at}` : undefined}
            aria-describedby={describedBy}
            onChange={(e) => {
              onChange(e.target.value);
              const tag = openTag(e.target.value, e.target.selectionStart);
              offer(tag ? matchingValues(tag.query) : []);
            }}
            onBlur={() => offer([])}
            onKeyDown={(e) => {
              if (!open || e.nativeEvent.isComposing) return;
              switch (e.key) {
                case "ArrowDown":
                  setAt((at + 1) % offered.length);
                  break;
                case "ArrowUp":
                  setAt((at + offered.length - 1) % offered.length);
                  break;
                case "Enter":
                case "Tab":
                  pick(offered[at]);
                  break;
                case "ArrowLeft":
                case "ArrowRight":
                case "Home":
                case "End":
                  offer([]);
                  return;
                default:
                  return;
              }
              e.preventDefault();
              e.stopPropagation();
            }}
          />
          {open && (
            <Values
              id={id}
              values={offered}
              at={at}
              onPick={pick}
              paneHandle={paneHandle}
            />
          )}
        </Popover.Anchor>
      </Popover.Root>
    </div>
  );
}

const preventDefault = (e: { preventDefault(): void }) => e.preventDefault();

function Values({
  id,
  values,
  at,
  onPick,
  paneHandle,
}: {
  id: string;
  values: TemplateValue[];
  at: number;
  onPick: (value: TemplateValue) => void;
  paneHandle: PaneHandle;
}) {
  const runs = useMemo(
    () =>
      TEMPLATE_VALUES.filter((v) => !v.about).map((v) => `{{ ${v.insert} }}`),
    [],
  );
  const previews = usePreviews(paneHandle, runs);
  const now = (value: TemplateValue) => {
    const preview = previews?.of.get(`{{ ${value.insert} }}`);
    if (!preview) return "";
    const text = preview.parts.map((part) => part.text).join("");
    return preview.problem || !text ? "(empty)" : visibleName(text);
  };

  return (
    <Popover.Portal>
      <Popover.Content
        id={`${id}-values`}
        role="listbox"
        aria-label="Variables"
        className={styles.values}
        align="start"
        sideOffset={4}
        collisionPadding={8}
        // The field keeps the focus, and closes the list when it loses it.
        onOpenAutoFocus={preventDefault}
        onCloseAutoFocus={preventDefault}
        onInteractOutside={preventDefault}
        onMouseDown={preventDefault}
      >
        {values.map((value, i) => (
          <div key={value.insert} role="presentation">
            {value.group !== values[i - 1]?.group && (
              <div className={styles.valueGroup} role="presentation">
                {value.group}
              </div>
            )}
            <div
              id={`${id}-value-${i}`}
              role="option"
              aria-selected={i === at}
              className={styles.value}
              ref={(row) => {
                if (i === at) row?.scrollIntoView({ block: "nearest" });
              }}
              onClick={() => onPick(value)}
            >
              <code>{value.label}</code>
              <span>{value.about ?? now(value)}</span>
            </div>
          </div>
        ))}
      </Popover.Content>
    </Popover.Portal>
  );
}
