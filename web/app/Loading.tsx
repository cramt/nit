import { useEffect, useState } from "react";
import icon from "../assets/icon.svg";
import { disposableInterval } from "../base/async";
import { useStore } from "../platform/state";
import { Check } from "../ui/icons";
import { Pixels } from "../ui/Working";

/** How often the elapsed time redraws. */
const TICK_MS = 100;

/** Seconds since `from`, ticking: only this re-renders. */
function Elapsed({ from }: { from: number }) {
  const [now, setNow] = useState(() => performance.now());
  useEffect(() => {
    const ticking = disposableInterval(() => setNow(performance.now()), TICK_MS);
    return () => ticking.dispose();
  }, []);
  return <span className="loading-time">{seconds(now - from)}</span>;
}

const seconds = (ms: number) => `${(Math.max(0, ms) / 1000).toFixed(1)}s`;

/**
 * What nit is doing while the review loads, one step at a time as the server reports them: the
 * one under way shimmers with its time running, the ones done keep what came of them. It fades in
 * only if loading takes a moment, so a fast load doesn't flash. index.html draws its first row
 * and nit's logo over it before the script runs; the fade is timed from page load, so taking
 * over doesn't restart it.
 */
export function Loading() {
  const steps = useStore((s) => s.loading);
  const [since] = useState(() => performance.now());
  return (
    <div className="loading" style={{ animationDelay: `${150 - since}ms` }}>
      <img className="loading-logo" src={icon} alt="" width={40} height={40} />
      <ol className="loading-steps" aria-live="polite">
        {steps.map((step) => (
          <li key={step.label} data-done={step.done || undefined}>
            {step.done ? <Check className="loading-mark" /> : <Pixels />}
            <span className="loading-label">{step.label}</span>
            {step.done ? (
              <>
                {step.detail ? <span className="loading-detail">{step.detail}</span> : null}
                <span className="loading-time">{seconds(step.ms ?? 0)}</span>
              </>
            ) : (
              <Elapsed from={step.startedAt} />
            )}
          </li>
        ))}
      </ol>
    </div>
  );
}
