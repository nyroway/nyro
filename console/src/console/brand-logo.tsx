import type { CSSProperties } from "react";

interface LetterDef {
  ch: string;
  x0: number;
  dx: number;
  delay: number;
  cls: string;
  d: string;
}

// Finalized D4 OPENLYNX wordmark -> merged double-slash LX monogram (single-color currentColor)
const WORDMARK_W = 249.11;
const D4_MERGED_PATH =
  "M4.20 6.00 L10.60 6.00 L36.91 42.00 L30.51 42.00 Z " +
  "M21.10 6.00 L27.50 6.00 L21.41 16.39 L17.86 11.53 Z " +
  "M30.51 6.00 L36.91 6.00 L26.64 23.53 L23.08 18.67 Z " +
  "M12.15 21.28 L15.70 26.14 L9.57 36.60 L12.58 36.60 L17.37 28.42 L20.92 33.28 L18.98 36.60 L23.35 36.60 L27.29 42.00 L0.00 42.00 Z";

const LETTERS: LetterDef[] = [
  {
    ch: "O", x0: 0, dx: -14, delay: 48, cls: "ch drop",
    d: "M15.50 5.30 H15.50 A15.50 16.20 0 0 1 31.00 21.50 V26.50 A15.50 16.20 0 0 1 15.50 42.70 H15.50 A15.50 16.20 0 0 1 0.00 26.50 V21.50 A15.50 16.20 0 0 1 15.50 5.30 Z M15.50 10.50 H15.50 A9.90 10.80 0 0 1 25.40 21.30 V26.70 A9.90 10.80 0 0 1 15.50 37.50 H15.50 A9.90 10.80 0 0 1 5.60 26.70 V21.30 A9.90 10.80 0 0 1 15.50 10.50 Z",
  },
  {
    ch: "P", x0: 37.8, dx: -18, delay: 32, cls: "ch drop",
    d: "M0.00 6.00 H13.60 A10.90 10.90 0 0 1 13.60 27.80 H5.60 V42.00 H0 Z M5.60 11.10 H13.60 A5.80 5.80 0 0 1 13.60 22.70 H5.60 Z",
  },
  {
    ch: "E", x0: 68.3, dx: -22, delay: 16, cls: "ch drop",
    d: "M0.00 6.00 L22.00 6.00 L22.00 11.20 L5.60 11.20 L5.60 21.00 L19.60 21.00 L19.60 26.20 L5.60 26.20 L5.60 36.80 L22.00 36.80 L22.00 42.00 L0.00 42.00 Z",
  },
  {
    ch: "N", x0: 97.1, dx: -26, delay: 0, cls: "ch drop",
    d: "M0.00 6.00 L6.40 6.00 L21.20 32.60 L21.20 6.00 L26.50 6.00 L26.50 42.00 L20.10 42.00 L5.30 15.40 L5.30 42.00 L0.00 42.00 Z",
  },
  {
    ch: "L", x0: 128.8, dx: -128.8, delay: 0, cls: "ch merge-l",
    d: "M21.10 6.00 L27.50 6.00 L9.57 36.60 L24.33 36.60 L27.50 42.00 L0.00 42.00 Z",
  },
  {
    ch: "Y", x0: 157.5, dx: -64.4, delay: 0, cls: "ch drop",
    d: "M0.00 6.00 L6.20 6.00 L13.50 21.20 L20.80 6.00 L27.00 6.00 L16.30 26.80 L16.30 42.00 L10.70 42.00 L10.70 26.80 Z",
  },
  {
    ch: "N2", x0: 188.7, dx: -64.4, delay: 18, cls: "ch drop",
    d: "M0.00 6.00 L6.40 6.00 L21.20 32.60 L21.20 6.00 L26.50 6.00 L26.50 42.00 L20.10 42.00 L5.30 15.40 L5.30 42.00 L0.00 42.00 Z",
  },
  {
    ch: "X", x0: 221.6, dx: -212.19, delay: 0, cls: "ch merge-x",
    d: "M0.00 6.00 L6.40 6.00 L27.50 42.00 L21.10 42.00 Z M21.10 6.00 L27.50 6.00 L18.46 21.43 L15.26 15.97 Z M9.04 26.57 L12.24 32.03 L6.40 42.00 L0.00 42.00 Z",
  },
];

export function OpenLynxWordmark({ collapsed = false, className = "" }: { collapsed?: boolean; className?: string }) {
  return (
    <svg
      className={"olx-logo" + (collapsed ? " is-collapsed" : "") + (className ? " " + className : "")}
      viewBox={`0 0 ${WORDMARK_W} 48`}
      fill="currentColor"
      fillRule="evenodd"
      aria-hidden="true"
    >
      {LETTERS.map(item => (
        <g
          key={item.ch}
          className={item.cls}
          style={{ "--x0": `${item.x0}px`, "--dx": `${item.dx}px`, "--delay": `${item.delay}ms` } as CSSProperties}
        >
          <path d={item.d} />
        </g>
      ))}
      <g
        className="ch fused"
        style={{ "--x0": "128.8px", "--dx": "-128.8px", "--delay": "0ms" } as CSSProperties}
      >
        <path d={D4_MERGED_PATH} />
      </g>
    </svg>
  );
}

export function OpenLynxMark({ className = "d4-mark" }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 64 64" fill="currentColor" fillRule="evenodd" aria-hidden="true">
      <g transform="translate(7.39 0.00) scale(1.3333)">
        <path d={D4_MERGED_PATH} />
      </g>
    </svg>
  );
}
