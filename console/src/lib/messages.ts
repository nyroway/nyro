export type Locale = "en-US" | "zh-CN";

export function resolveInitialLocale(saved: string | null | undefined): Locale {
  return saved === "zh-CN" || saved === "en-US" ? saved : "en-US";
}
