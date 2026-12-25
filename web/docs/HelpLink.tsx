import { IconButton } from "../ui/IconButton";
import { Help } from "../ui/icons";
import { openDocs } from "./links";
import type { DocsPageId } from "./toc";

/** The "?" in a panel's header: the docs' page about it, on the site. F1 opens the same page from the keyboard. */
export function HelpLink({ page, label }: { page: DocsPageId; label: string }) {
  return (
    <IconButton label={label} keys="F1" onClick={() => openDocs(page)}>
      <Help />
    </IconButton>
  );
}
