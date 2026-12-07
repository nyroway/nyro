import { useEffect, useId, useRef, type ReactNode } from "react";
import { X } from "lucide-react";

export function Drawer({
  title,
  closeLabel,
  onClose,
  busy = false,
  wide = false,
  children,
}: {
  title: string;
  closeLabel: string;
  onClose: () => void;
  busy?: boolean;
  wide?: boolean;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={"drawer" + (wide ? " wide" : "")}
      aria-labelledby={heading}
      onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}
      onClick={event => {
        if (!busy && event.target === event.currentTarget && event.clientX < event.currentTarget.getBoundingClientRect().left) onClose();
      }}
    >
      <header>
        <h2 id={heading}>{title}</h2>
        <button className="icon-button" disabled={busy} aria-label={closeLabel} onClick={onClose}><X /></button>
      </header>
      <div className="drawer-body">{children}</div>
    </dialog>
  );
}
