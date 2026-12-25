/**
 * A notification nit's server couldn't hand to the system (none on this machine, or turned off
 * for nit there), shown by an open tab with the browser's own: only where you allowed it in
 * Settings, Notifications, and only while this tab isn't the window you are in. Every open tab
 * hears it, so it carries one tag: the browser shows it once.
 */
export function showInBrowser(note: { title: string; body: string; to: string }) {
  if (typeof Notification === "undefined" || Notification.permission !== "granted" || document.hasFocus()) return;
  const shown = new Notification(note.title, { body: note.body, tag: `nit:${note.title}:${note.to}` });
  shown.onclick = () => {
    window.focus();
    if (location.pathname !== note.to) location.assign(note.to);
    shown.close();
  };
}
