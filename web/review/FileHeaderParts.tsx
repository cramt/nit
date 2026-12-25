import { Menu } from "@base-ui/react/menu";
import type { FileDiffMetadata } from "@pierre/diffs";
import { IDraftsService } from "../platform/draftsService";
import { changeAt, rows } from "../platform/lines";
import { IReviewService } from "../platform/reviewService";
import { useStore } from "../platform/state";
import { useService, useServices } from "../platform/useService";
import { IconButton } from "../ui/IconButton";
import { ChatPlusIn, Check, CompressLines, Crosshair, ExpandLines, More, NavArrowDown, NavArrowUp } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { MENU_ITEM, type MenuItem, POPUP } from "../ui/Menu";
import { Tooltip } from "../ui/Tooltip";
import { fileMenu } from "./files/ChangedTree";
import { revealOpenFile } from "./files/reveal";

/**
 * Which change of the file the cursor is on, and the buttons that step between them (p and n).
 * Past the last change, n goes on to the next file's first: the button says so.
 */
export function ChangeStepper({ file, full }: { file: FileDiffMetadata; full: boolean }) {
  const review = useService(IReviewService);
  const lines = rows(file, full);
  const cursor = useStore((s) => s.cursor);
  const { at, of } = changeAt(lines, cursor);
  if (!of) return null;
  const last = at >= of;
  return (
    <span className="flex shrink-0 items-center gap-0.5 @max-xl/pane:hidden">
      <span className="pr-1 text-caption whitespace-nowrap text-ink-3 tabular-nums">
        {at ? (
          <>
            Change {/* As wide as the count, so the buttons stay put while you step. */}
            <span className="inline-block text-right text-ink-2" style={{ minWidth: `${String(of).length}ch` }}>
              {at}
            </span>{" "}
            of {of}
          </>
        ) : (
          `${of} ${of === 1 ? "change" : "changes"}`
        )}
      </span>
      <IconButton label="Previous change" keys="p" size="sm" onClick={() => review.jumpToChange(-1)}>
        <NavArrowUp />
      </IconButton>
      <IconButton
        label={last ? "Next file's first change" : "Next change"}
        keys="n"
        size="sm"
        onClick={() => review.jumpToChange(1)}
      >
        <NavArrowDown />
      </IconButton>
    </span>
  );
}

type Action = Extract<MenuItem, { run: () => void }>;

/**
 * What you do to the open file now and then, behind one button: show it whole, comment on it,
 * find it in the file list, and the file list's own right-click rows. Each keeps its key.
 */
export function FileActions({ file, full, image }: { file: FileDiffMetadata; full: boolean; image: boolean }) {
  const services = useServices();
  const review = useService(IReviewService);
  const drafts = useService(IDraftsService);
  // Opening it and marking it viewed are already a click away: the header has both.
  const more = (fileMenu(file.name, services) ?? []).filter(
    (it): it is Action =>
      !!it && "run" in it && it.keys !== "C" && it.label !== "Open" && !String(it.label).includes("viewed"),
  );
  const first: (Action & { checked?: boolean })[] = [
    ...(image
      ? []
      : [
          {
            label: "Show the whole file",
            icon: full ? <CompressLines /> : <ExpandLines />,
            keys: "f",
            checked: full,
            run: () => void review.showWholeFile(file.name, !full),
          },
        ]),
    { label: "Comment on file", icon: <ChatPlusIn />, keys: "C", run: () => drafts.startFileComment() },
    { label: "Reveal in the file list", icon: <Crosshair />, keys: "g f", run: () => revealOpenFile(services) },
  ];
  return (
    <Menu.Root>
      <Tooltip label="More for this file">
        <Menu.Trigger
          aria-label="More for this file"
          className="flex size-7 shrink-0 items-center justify-center rounded-control text-ink-2 transition hover:bg-hover hover:text-ink active:scale-97 data-popup-open:bg-selected data-popup-open:text-ink"
        >
          <More width={16} height={16} weight="bold" />
        </Menu.Trigger>
      </Tooltip>
      <Menu.Portal>
        <Menu.Positioner className="z-50 outline-none" sideOffset={4} align="end">
          <Menu.Popup className={`${POPUP} min-w-[230px] p-1`}>
            {first.map((it) => (
              <Menu.Item key={String(it.label)} className={MENU_ITEM} onClick={it.run}>
                <span className="flex size-4 shrink-0 items-center justify-center text-ink-3 [&_svg]:size-3.5">
                  {it.icon}
                </span>
                <span className="min-w-0 flex-1 truncate">{it.label}</span>
                {it.checked ? <Check width={14} height={14} className="text-accent-ink" /> : null}
                {it.keys ? <Kbd k={it.keys} quiet bound /> : null}
              </Menu.Item>
            ))}
            {more.length ? <div className="mx-1 my-1 h-px bg-line" /> : null}
            {more.map((it) => (
              <Menu.Item key={String(it.label)} className={MENU_ITEM} onClick={it.run}>
                <span className="flex size-4 shrink-0 items-center justify-center text-ink-3 [&_svg]:size-3.5">
                  {it.icon}
                </span>
                <span className="min-w-0 flex-1 truncate">{it.label}</span>
              </Menu.Item>
            ))}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}
