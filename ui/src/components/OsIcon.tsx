// SPDX-License-Identifier: GPL-3.0-or-later
import type { OsFamily } from "../api";

/** Icono genérico por familia de sistema (sin logotipos de marca). */
export function OsIcon({ os, size = 32 }: { os: OsFamily; size?: number }) {
  const letter = os === "linux" ? "L" : os === "windows" ? "W" : "?";
  return (
    <span className={`os-icon os-${os}`} style={{ width: size, height: size, fontSize: size * 0.45 }} aria-hidden>
      {letter}
    </span>
  );
}
