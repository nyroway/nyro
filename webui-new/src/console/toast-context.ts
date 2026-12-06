import { createContext, useContext } from "react";

export type NotifyFn = (message: string, tone?: "ok" | "err") => void;

export const ToastContext = createContext<NotifyFn>(() => {});

export function useToast() {
  return useContext(ToastContext);
}
