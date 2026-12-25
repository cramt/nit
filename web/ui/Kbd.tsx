import { keyLabel } from "./keys";
import { useBinding } from "./useBinding";

/**
 * A key, drawn as a key you press: a sequence ("g d") is a key for each step, with "then" between. `quiet` draws the
 * label alone, for a hint in a row. With `bound`, `k` is an action's default key and the key you
 * bound to it shows instead.
 */
export function Kbd({ k, quiet = false, bound = false }: { k: string; quiet?: boolean; bound?: boolean }) {
  const yours = useBinding(bound ? k : undefined);
  const shown = bound ? yours : k;
  if (!shown) return null;
  const label = keyLabel(shown);
  const cap = `inline-flex h-5 min-w-5 items-center justify-center rounded-chip px-1 font-sans text-micro font-medium ${
    quiet ? "text-ink-3" : "bg-hover text-ink-2 shadow-key"
  }`;
  const steps = label.split(" ");
  if (quiet || steps.length === 1)
    return (
      <kbd data-key="" className={cap}>
        {label}
      </kbd>
    );
  // A sequence reads "g then d", so it never looks like two keys pressed together.
  return (
    <kbd data-key="" className="inline-flex items-center gap-1">
      {steps.map((step, i) => (
        <span key={`${i}:${step}`} className="contents">
          {i ? <span className="text-micro text-ink-3"> then </span> : null}
          <kbd data-key="" className={cap}>
            {step}
          </kbd>
        </span>
      ))}
    </kbd>
  );
}
