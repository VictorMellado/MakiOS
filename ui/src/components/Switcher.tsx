// SPDX-License-Identifier: GPL-3.0-or-later
import { STATE_LABEL, type Session } from "../api";
import { OsIcon } from "./OsIcon";

/** Entry of the quick switcher: a session, or `null` for the MakiOS desktop. */
export type SwitchTarget = Session | null;

interface Props {
  items: SwitchTarget[];
  index: number;
  onPick: (i: number) => void;
}

/** Alt-Tab style overlay shown while holding Ctrl+Alt and pressing Space. */
export function Switcher({ items, index, onPick }: Props) {
  return (
    <div className="switcher-backdrop">
      <div className="switcher" role="listbox" aria-label="Cambiar de sistema">
        {items.map((it, i) => (
          <button
            key={it?.uuid ?? "home"}
            role="option"
            aria-selected={i === index}
            className={`switch-item ${i === index ? "selected" : ""}`}
            onClick={() => onPick(i)}
          >
            {it ? <OsIcon os={it.os} size={56} /> : <img src="/maki.svg" alt="" width={56} height={56} />}
            <span className="switch-name">{it ? it.name : "Escritorio"}</span>
            <span className="muted small">{it ? STATE_LABEL[it.state] : "MakiOS"}</span>
          </button>
        ))}
      </div>
      <p className="switcher-hint muted">Suelta Ctrl+Alt para cambiar · Esc para cancelar</p>
    </div>
  );
}
