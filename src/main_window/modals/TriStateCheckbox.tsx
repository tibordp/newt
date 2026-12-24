/// A checkbox whose `null` is neither: files that differ, left as they are.
export function TriStateCheckbox({
  checked,
  onChange,
  label,
  disabled,
}: {
  checked: boolean | null;
  onChange: () => void;
  label?: string;
  disabled?: boolean;
}) {
  return (
    <input
      type="checkbox"
      // WebKit on a Mac only tabs to a checkbox with a tabindex.
      tabIndex={0}
      aria-label={label}
      disabled={disabled}
      checked={checked === true}
      ref={(el) => {
        if (el) el.indeterminate = checked === null;
      }}
      onChange={onChange}
    />
  );
}
