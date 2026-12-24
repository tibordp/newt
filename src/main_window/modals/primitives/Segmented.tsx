import styles from "./Segmented.module.scss";

/// A few choices side by side, one of them picked. Arrow keys move the
/// choice; Tab reaches only the picked one.
export function Segmented<T extends string>({
  options,
  value,
  onChange,
  labelledBy,
}: {
  options: readonly { value: T; label: string }[];
  value: T;
  onChange: (value: T) => void;
  labelledBy: string;
}) {
  const at = options.findIndex((option) => option.value === value);
  return (
    <div
      className={styles.segmented}
      role="radiogroup"
      aria-labelledby={labelledBy}
      onKeyDown={(e) => {
        const step =
          e.key === "ArrowRight" || e.key === "ArrowDown"
            ? 1
            : e.key === "ArrowLeft" || e.key === "ArrowUp"
              ? -1
              : 0;
        if (!step) return;
        e.preventDefault();
        const next = (at + step + options.length) % options.length;
        onChange(options[next].value);
        (e.currentTarget.children[next] as HTMLElement).focus();
      }}
    >
      {options.map((option, i) => (
        <button
          key={option.value}
          type="button"
          role="radio"
          aria-checked={i === at}
          tabIndex={i === Math.max(at, 0) ? 0 : -1}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}
