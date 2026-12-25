import React, { useState } from "react";

type Props = { title: string; onClose?: () => void };

export function Panel({ title, onClose }: Props) {
  const [open, setOpen] = useState(false);
  const toggle = () => setOpen(!open);
  return (
    <section aria-label={title} onClick={toggle}>
      {open ? <Body text="…ünïcödé…" /> : null}
      <button onClick={onClose}>×</button>
    </section>
  );
}

const Body = ({ text }: { text: string }) => <p>{text}</p>;

export default class Legacy extends React.Component<Props> {
  render() {
    return <Panel {...this.props} />;
  }
}
