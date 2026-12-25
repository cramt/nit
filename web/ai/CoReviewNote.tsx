import { useState } from "react";
import { MessageLine, MessageSlot } from "../conversation/Message";
import { Check, Sparks } from "../ui/icons";
import { Note } from "./AgentPanel";
import type { CoReviewNote } from "./coReviewNotes";

const LABEL = { cleared: "Checked, fine", structure: "How it is built", read: "Covered" };

/**
 * What the co-review said about these lines short of a finding, under them: one quiet line on the
 * same edge as every other message. Nothing to accept or post. A click shows all of it.
 */
export function CoReviewNoteRow({ note }: { note: CoReviewNote }) {
  const [open, setOpen] = useState(false);
  return (
    <MessageSlot>
      <MessageLine
        mark={note.kind === "cleared" ? <Check /> : <Sparks />}
        label={`${LABEL[note.kind]}${note.about ? ` · line ${note.about}` : ""}`}
        text={<Note text={note.text} />}
        open={open}
        onToggle={() => setOpen((o) => !o)}
      >
        <p className="whitespace-pre-wrap">
          <Note text={note.text} />
        </p>
        {note.why ? (
          <p className="mt-1 whitespace-pre-wrap text-ink-3">
            <Note text={note.why} />
          </p>
        ) : null}
      </MessageLine>
    </MessageSlot>
  );
}
