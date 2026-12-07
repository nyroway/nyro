import { useCallback, useState, type ReactNode } from "react";
import { AlertCircle, Check } from "lucide-react";
import { ToastContext } from "./toast-context";

interface ToastItem {
  id: number;
  message: string;
  tone: "ok" | "err";
}

let nextId = 1;

export function ToastProvider({ children }: { children: ReactNode }) {
  const [items, setItems] = useState<ToastItem[]>([]);
  const notify = useCallback((message: string, tone: "ok" | "err" = "ok") => {
    const id = nextId++;
    setItems(prev => [...prev.slice(-3), { id, message, tone }]);
    window.setTimeout(() => {
      setItems(prev => prev.filter(item => item.id !== id));
    }, 2600);
  }, []);

  return (
    <ToastContext.Provider value={notify}>
      {children}
      <div className="toasts" aria-live="polite">
        {items.map(item => (
          <div key={item.id} className={"toast " + item.tone}>
            {item.tone === "err" ? <AlertCircle /> : <Check />}
            <span>{item.message}</span>
          </div>
        ))}
      </div>
    </ToastContext.Provider>
  );
}
