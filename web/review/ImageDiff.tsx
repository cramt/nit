import type { FileDiffMetadata } from "@pierre/diffs";
import { type CSSProperties, useEffect, useState } from "react";
import { base } from "../platform/api";
import { TextSegmented } from "../ui/Segmented";
import { Switch } from "../ui/Switch";
import { Waiting } from "../ui/Working";
import { hasPixelDiff } from "./images";

type Loaded = { src: string; bytes: number | null } | "missing" | null;

/**
 * One side's image, shown from `/api/image` itself (never a `blob:` URL, which would drop the
 * sandbox CSP an SVG opened in its own tab needs); a HEAD gives its size. `version` (the git
 * object id) busts the cache.
 */
function useImage(side: "old" | "new", path: string | null, version: string | undefined): Loaded {
  const [loaded, setLoaded] = useState<Loaded>(null);
  useEffect(() => {
    setLoaded(null);
    if (!path) return;
    let live = true;
    const src = `${base}/api/image?${new URLSearchParams({ side, path, v: version ?? "" })}`;
    fetch(src, { method: "HEAD" })
      .then((r) => {
        if (!live) return;
        const length = r.headers.get("content-length");
        setLoaded(r.ok ? { src, bytes: length ? Number(length) : null } : "missing");
      })
      .catch(() => live && setLoaded("missing"));
    return () => {
      live = false;
    };
  }, [side, path, version]);
  return loaded;
}

const size = (n: number) =>
  n < 1024 ? `${n} B` : n < 1024 * 1024 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1024 / 1024).toFixed(1)} MB`;

function Side({ label, image, tone }: { label: string; image: Loaded; tone: "red" | "green" }) {
  const [dims, setDims] = useState<{ w: number; h: number } | null>(null);
  const src = image && image !== "missing" ? image.src : null;
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new picture is measured afresh
  useEffect(() => setDims(null), [src]);
  return (
    <figure className="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
      <figcaption className="flex items-center gap-2 text-caption text-ink-3 tabular-nums">
        <span className={`font-medium ${tone === "red" ? "text-red" : "text-green"}`}>{label}</span>
        {dims ? (
          <span>
            {dims.w} × {dims.h}
          </span>
        ) : null}
        {image && image !== "missing" && image.bytes !== null ? <span>{size(image.bytes)}</span> : null}
      </figcaption>
      <div className="image-backdrop relative grid min-h-40 flex-1 place-items-center rounded-card inset-ring inset-ring-line">
        {src ? (
          <img
            src={src}
            alt={label}
            className="absolute inset-4 m-auto max-h-[calc(100%-2rem)] max-w-[calc(100%-2rem)] object-contain"
            onLoad={(e) => setDims({ w: e.currentTarget.naturalWidth, h: e.currentTarget.naturalHeight })}
          />
        ) : image === "missing" ? (
          <span className="text-body text-ink-3">Couldn't load this image</span>
        ) : null}
      </div>
    </figure>
  );
}

type Dims = { width: number; height: number };
/** What `/api/image-diff` says about a changed picture. */
type Compared =
  | { old: Dims; new: Dims; identical: boolean; count: number; percentage: number }
  | { unreadable: "format" | "size" | "broken" };
/** How far apart two colours may be (0 to 1) and still count as the same. */
const DEFAULT_TOLERANCE = 0.1;

function useCompared(query: string): Compared | "failed" | null {
  const [compared, setCompared] = useState<Compared | "failed" | null>(null);
  useEffect(() => {
    let live = true;
    fetch(`${base}/api/image-diff?${query}`)
      .then((r) => (r.ok ? r.json() : Promise.reject()))
      .then((c: Compared) => live && setCompared(c))
      .catch(() => live && setCompared("failed"));
    return () => {
      live = false;
    };
  }, [query]);
  return compared;
}

const dims = (d: Dims) => `${d.width}×${d.height}`;
const percent = (p: number) => `${p >= 10 ? p.toFixed(0) : p >= 0.1 ? p.toFixed(1) : p.toPrecision(1)}%`;
const FORMAT_NAMES: Record<string, string> = { svg: "an SVG", gif: "a GIF", webp: "a WebP", avif: "an AVIF" };

/** Why the pixels can't be compared, said plainly. */
function unreadable(why: "format" | "size" | "broken", name: string) {
  const ext = name.split(".").pop()?.toLowerCase() ?? "";
  if (why === "format")
    return `The pixel diff reads PNGs and JPEGs, and this is ${FORMAT_NAMES[ext] ?? `a .${ext} file`}`;
  if (why === "size") return "Too large for a pixel diff: it compares pictures up to 25 megapixels";
  return "One side doesn't decode, so its pixels can't be compared";
}

/** The picture box, as large as the stage allows and no larger than the picture itself. */
const fit = (d: Dims): CSSProperties => ({
  aspectRatio: `${d.width} / ${d.height}`,
  width: `min(100cqw, ${d.width}px, calc(100cqh * ${d.width / d.height}))`,
});

/**
 * The changed pixels of a picture with both sides: in red over the picture faded to grey, or the
 * two sides under a divider to drag. The tolerance and anti-aliasing change what counts.
 */
function PixelDiff({
  file,
  layout,
  before,
  after,
}: {
  file: FileDiffMetadata;
  layout: "split" | "unified";
  before: Loaded;
  after: Loaded;
}) {
  const [tolerance, setTolerance] = useState(DEFAULT_TOLERANCE);
  // The slider's place while it moves: each place would be a comparison, so only where it stops is.
  const [sliding, setSliding] = useState<number | null>(null);
  const [antialiasing, setAntialiasing] = useState(false);
  const [view, setView] = useState<"highlight" | "swipe">("highlight");
  const [divider, setDivider] = useState(50);
  const query = new URLSearchParams({
    path: file.name,
    prev: file.prevName ?? file.name,
    threshold: String(tolerance),
    aa: antialiasing ? "1" : "0",
    v: `${file.prevObjectId ?? ""}:${file.newObjectId ?? ""}`,
  }).toString();
  const compared = useCompared(query);
  const ready = compared && compared !== "failed" && !("unreadable" in compared) ? compared : null;
  const sameSize = !!ready && ready.old.width === ready.new.width && ready.old.height === ready.new.height;
  // Identical pixels have nothing to tune or highlight: the picture is shown as it is.
  const changed = ready && !ready.identical ? ready : null;
  const swiping = view === "swipe" && sameSize;
  const commit = () => {
    if (sliding !== null) setTolerance(sliding);
    setSliding(null);
  };
  const shown = sliding ?? tolerance;
  const oldSrc = before && before !== "missing" ? before.src : null;
  const newSrc = after && after !== "missing" ? after.src : null;

  const summary = !compared ? (
    <Waiting>Comparing pixels</Waiting>
  ) : compared === "failed" ? (
    <span className="text-ink-3">Couldn't compare these pictures</span>
  ) : "unreadable" in compared ? (
    <span className="text-ink-3">{unreadable(compared.unreadable, file.name)}</span>
  ) : compared.identical ? (
    <span className="text-ink">Same pixels, only the file changed</span>
  ) : !sameSize ? (
    <span className="text-ink">
      Different sizes: {dims(compared.old)} → {dims(compared.new)}
      <span className="ml-2 text-ink-3">{percent(compared.percentage)} of pixels differ</span>
    </span>
  ) : compared.count === 0 ? (
    <span className="text-ink">No pixel changed beyond the tolerance</span>
  ) : (
    <span className="text-ink">
      {percent(compared.percentage)} of pixels changed
      <span className="ml-2 text-ink-3">
        {compared.count.toLocaleString()} {compared.count === 1 ? "pixel" : "pixels"}
      </span>
    </span>
  );

  return (
    <div className="flex h-full flex-col gap-2 p-4">
      <div className="flex min-h-7 flex-wrap items-center gap-x-4 gap-y-2 text-caption tabular-nums" aria-live="polite">
        {summary}
        {changed ? (
          <div className="ml-auto flex flex-wrap items-center gap-x-4 gap-y-2 text-ink-2">
            {sameSize ? (
              <TextSegmented
                label="How to show the change"
                value={view}
                onChange={setView}
                options={[
                  { value: "highlight", label: "Highlight" },
                  { value: "swipe", label: "Swipe" },
                ]}
              />
            ) : null}
            <label className="flex items-center gap-2">
              Tolerance
              <input
                type="range"
                min={0}
                max={0.5}
                step={0.01}
                value={shown}
                aria-valuetext={shown.toFixed(2)}
                onChange={(e) => setSliding(Number(e.currentTarget.value))}
                onPointerUp={commit}
                onKeyUp={commit}
                onBlur={commit}
                className="h-1 w-24 cursor-pointer [accent-color:var(--accent-solid)]"
              />
              <span className="w-7 text-ink-3">{shown.toFixed(2)}</span>
            </label>
            <span className="flex items-center gap-2">
              <Switch on={antialiasing} onChange={setAntialiasing} label="Ignore anti-aliasing" />
              <span aria-hidden>Ignore anti-aliasing</span>
            </span>
          </div>
        ) : null}
      </div>
      {compared && !ready ? (
        // The pixels can't be compared: the pictures themselves still can.
        <div className={`flex min-h-0 flex-1 gap-4 ${layout === "split" ? "flex-row" : "flex-col"}`}>
          <Side label="Before" image={before} tone="red" />
          <Side label="After" image={after} tone="green" />
        </div>
      ) : (
        <div className="image-backdrop relative min-h-40 flex-1 rounded-card inset-ring inset-ring-line">
          <div className="absolute inset-4 grid place-items-center @container-[size]">
            {ready && oldSrc && newSrc ? (
              <div className="relative" style={fit(ready.old)}>
                {!changed ? (
                  <img src={newSrc} alt="After" className="absolute inset-0 size-full" />
                ) : swiping ? (
                  <>
                    <input
                      type="range"
                      min={0}
                      max={100}
                      value={divider}
                      aria-label="Divider between before and after"
                      aria-valuetext={`${divider}% before`}
                      onChange={(e) => setDivider(Number(e.currentTarget.value))}
                      className="peer absolute inset-0 z-10 size-full cursor-ew-resize appearance-none bg-transparent opacity-0"
                    />
                    <img src={oldSrc} alt="Before" className="absolute inset-0 size-full" />
                    <img
                      src={newSrc}
                      alt="After"
                      className="absolute inset-0 size-full"
                      style={{ clipPath: `inset(0 0 0 ${divider}%)` }}
                    />
                    <span
                      aria-hidden
                      className="pointer-events-none absolute inset-y-0 w-px bg-accent-solid shadow-[0_0_0_1px_var(--page)] peer-focus-visible:w-0.5 peer-focus-visible:bg-accent"
                      style={{ left: `${divider}%` }}
                    />
                    <span className="pointer-events-none absolute top-2 left-2 rounded-chip bg-surface px-1.5 text-caption font-medium text-red shadow-raised">
                      Before
                    </span>
                    <span className="pointer-events-none absolute top-2 right-2 rounded-chip bg-surface px-1.5 text-caption font-medium text-green shadow-raised">
                      After
                    </span>
                  </>
                ) : (
                  <>
                    {/* The mask is drawn on the old picture's pixels: under it, the picture that size. */}
                    <img
                      src={sameSize ? newSrc : oldSrc}
                      alt={sameSize ? "After" : "Before"}
                      className="absolute inset-0 size-full opacity-35 grayscale"
                    />
                    <img
                      src={`${base}/api/image-diff?${query}&mask=1`}
                      alt="Changed pixels"
                      className="absolute inset-0 size-full [filter:drop-shadow(0_0_1px_var(--red))] [image-rendering:pixelated]"
                    />
                  </>
                )}
              </div>
            ) : null}
          </div>
        </div>
      )}
    </div>
  );
}

/**
 * A changed image: before and after, side by side in split layout or stacked in unified, or its
 * pixel diff when `diff` is on and it has both sides.
 */
export function ImageDiff({
  file,
  layout,
  diff,
}: {
  file: FileDiffMetadata;
  layout: "split" | "unified";
  diff: boolean;
}) {
  const hasOld = file.type !== "new";
  const hasNew = file.type !== "deleted";
  const before = useImage("old", hasOld ? (file.prevName ?? file.name) : null, file.prevObjectId);
  const after = useImage("new", hasNew ? file.name : null, file.newObjectId);
  if (diff && hasPixelDiff(file))
    return <PixelDiff key={file.name} file={file} layout={layout} before={before} after={after} />;
  return (
    <div className={`flex h-full gap-4 p-4 ${layout === "split" ? "flex-row" : "flex-col"}`}>
      {hasOld ? <Side label={hasNew ? "Before" : "Deleted"} image={before} tone="red" /> : null}
      {hasNew ? <Side label={hasOld ? "After" : "Added"} image={after} tone="green" /> : null}
    </div>
  );
}
