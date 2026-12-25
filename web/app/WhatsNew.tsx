import { useQuery } from "@tanstack/react-query";
import { Markdown } from "../conversation/Comments";
import { notesBetween, releasesOf } from "../platform/changes";
import { reasonOf } from "../platform/errors";
import { changesQuery } from "../platform/query";
import { setState, useStore } from "../platform/state";
import { IUpdateService } from "../platform/updateService";
import { useService } from "../platform/useService";
import { Button } from "../ui/Button";
import { IconButton } from "../ui/IconButton";
import { Xmark } from "../ui/icons";
import { Kbd } from "../ui/Kbd";
import { SidePanel, SidePanelBody } from "../ui/SidePanel";
import { Waiting } from "../ui/Working";

const RELEASES = "https://github.com/sidwebworks/nit/releases";

/** What the sheet says it shows: what a newer nit brings, what changed since an update, or all. */
function heading(from: string | null, to: string, upcoming: boolean) {
  if (upcoming) return { title: `What nit ${to} brings`, about: from ? `Since nit ${from}, the version you have` : "" };
  if (from) return { title: `What's new in nit ${to}`, about: `Since nit ${from}, the version you had` };
  return { title: "What's new in nit", about: "Every release, newest first" };
}

/**
 * Release notes, from `CHANGES.md`: this nit's own after it updates, or a newer one's before it is
 * installed, with the update a click away. Opened from the update's badge, its toast once installed, About and ⌘K.
 */
export function WhatsNew() {
  const asked = useStore((s) => s.whatsNew);
  const update = useStore((s) => s.update);
  const updates = useService(IUpdateService);
  const q = useQuery({ ...changesQuery(asked?.to ?? null), enabled: asked !== null });
  const close = () => setState({ whatsNew: null });
  const to = asked?.to ?? q.data?.version ?? "";
  const { title, about } = heading(asked?.from ?? null, to, asked?.upcoming ?? false);
  const releases = q.data ? notesBetween(releasesOf(q.data.text), asked?.from ?? null, q.data.version) : [];
  const canInstall = asked?.upcoming && update?.latest === asked.to && update.install !== "source";
  return (
    <SidePanel open={asked !== null} onOpenChange={(open) => !open && close()} width="w-[560px]">
      <header className="shrink-0 px-6 pt-4 pb-4 shadow-hairline-b">
        <div className="flex items-start gap-2">
          <div className="min-w-0 flex-1">
            <SidePanel.Title className="text-display font-semibold text-balance text-ink">{title}</SidePanel.Title>
            {about ? (
              <SidePanel.Description className="mt-1 text-body text-ink-3">{about}</SidePanel.Description>
            ) : null}
          </div>
          <span className="flex items-center gap-1">
            <Kbd k="Esc" quiet />
            <IconButton label="Close" keys="Esc" onClick={close}>
              <Xmark />
            </IconButton>
          </span>
        </div>
      </header>
      <SidePanelBody className="px-6 py-4">
        {q.isPending ? (
          <Waiting className="text-body">Reading the notes</Waiting>
        ) : q.isError ? (
          <p className="text-body text-ink-2">
            {reasonOf(q.error)}{" "}
            <a
              href={asked?.to ? `${RELEASES}/tag/v${asked.to}` : RELEASES}
              target="_blank"
              rel="noreferrer"
              className="text-accent-ink underline-offset-2 hover:underline"
            >
              Read them on GitHub
            </a>
          </p>
        ) : releases.length ? (
          releases.map((r) => (
            <section key={r.version} aria-label={`nit ${r.version}`} className="pb-5 last:pb-0">
              <h3 className="pb-1 text-body font-semibold text-ink tabular-nums">nit {r.version}</h3>
              <div className="text-body text-ink-2">
                <Markdown source={r.notes} />
              </div>
            </section>
          ))
        ) : (
          <p className="text-body text-ink-3">Nothing new since nit {asked?.from}.</p>
        )}
      </SidePanelBody>
      {canInstall ? (
        <footer className="flex shrink-0 justify-end px-6 py-3 shadow-hairline-t">
          <Button
            tone="primary"
            onClick={() => {
              close();
              return updates.startUpdate();
            }}
          >
            Update and restart
          </Button>
        </footer>
      ) : null}
    </SidePanel>
  );
}
