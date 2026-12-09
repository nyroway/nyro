import { useEffect, useId, useRef, type ReactNode } from "react";
import { X } from "lucide-react";

export function Dialog({
  title,
  closeLabel,
  onClose,
  busy = false,
  layout = "drawer",
  icon,
  children,
}: {
  title: string;
  closeLabel: string;
  onClose: () => void;
  busy?: boolean;
  layout?: "drawer" | "picker" | "compact";
  icon?: ReactNode;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    dialog.querySelector<HTMLElement>("[data-initial-focus]")?.focus({ preventScroll: true });
    return () => dialog.close();
  }, []);
  return (
    <dialog
      ref={ref}
      className={layout === "drawer" ? "drawer" : `console-modal ${layout}-modal`}
      aria-labelledby={heading}
      onCancel={event => { event.preventDefault(); if (!busy) onClose(); }}
      onClick={event => {
        if (busy || event.target !== event.currentTarget) return;
        const { left, right, top, bottom } = event.currentTarget.getBoundingClientRect();
        if (event.clientX < left || event.clientX > right || event.clientY < top || event.clientY > bottom) onClose();
      }}
    >
      <header>
        {icon}
        <h2 id={heading}>{title}</h2>
        <button className="icon-button" disabled={busy} aria-label={closeLabel} onClick={onClose}><X /></button>
      </header>
      <div className={layout === "drawer" ? "drawer-body" : "modal-body"}>{children}</div>
    </dialog>
  );
}
