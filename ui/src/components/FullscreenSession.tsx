// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useRef, useState } from "react";
import type { Display, Session } from "../api";
import { OsIcon } from "./OsIcon";
import { VmScreen, type VmScreenHandle } from "./VmScreen";

interface Props {
  session: Session;
  visible: boolean;
  /** Open sessions, for the edge bar. */
  dock: Session[];
  revealBar: number;
  /** Screen rectangle to cover (performance mode on one screen); null = everything. */
  area: Display | null;
  onActivate: (uuid: string) => void;
  onHome: () => void;
  onWindowed: () => void;
}

/**
 * A VM that takes the whole screen, like using a separate computer.
 * Kept mounted while hidden so that switching back is instant.
 * Moving the pointer to the top edge reveals a bar to switch systems.
 */
export function FullscreenSession({ session, visible, dock, revealBar, area, onActivate, onHome, onWindowed }: Props) {
  const screen = useRef<VmScreenHandle>(null);
  const [bar, setBar] = useState(false);
  const hideTimer = useRef<ReturnType<typeof setTimeout>>(undefined);

  const show = () => {
    clearTimeout(hideTimer.current);
    setBar(true);
  };
  const hideSoon = (ms = 400) => {
    clearTimeout(hideTimer.current);
    hideTimer.current = setTimeout(() => {
      setBar(false);
      screen.current?.focus();
    }, ms);
  };

  // A hotkey can ask to reveal the bar briefly.
  useEffect(() => {
    if (revealBar && visible) {
      show();
      hideSoon(2500);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [revealBar]);

  useEffect(() => () => clearTimeout(hideTimer.current), []);

  const toggleBrowserFullscreen = async () => {
    if (document.fullscreenElement) await document.exitFullscreen();
    else await document.documentElement.requestFullscreen().catch(() => undefined);
  };

  return (
    <div
      className={`fs-layer ${visible ? "visible" : ""}`}
      aria-hidden={!visible}
      style={area ? { left: area.x, top: area.y, width: area.width, height: area.height, right: "auto", bottom: "auto" } : undefined}
    >
      <VmScreen ref={screen} uuid={session.uuid} state={session.state} focused={visible && !bar} resizeGuest />
      <div className="edge-hotzone" onPointerEnter={show} />
      <div className={`edge-bar ${bar ? "shown" : ""}`} onPointerEnter={show} onPointerLeave={() => hideSoon()}>
        <button className="edge-home" onClick={onHome} title="Escritorio de MakiOS (Ctrl+Alt+0)">
          <img src="/maki.svg" alt="" width={20} height={20} /> MakiOS
        </button>
        <div className="edge-dock">
          {dock.map((s) => (
            <button key={s.uuid} className={`dock-item ${s.uuid === session.uuid ? "current" : ""}`} onClick={() => onActivate(s.uuid)}>
              <OsIcon os={s.os} size={18} />
              {s.name}
              <span className={`dot dot-${s.state}`} />
            </button>
          ))}
        </div>
        <div className="spacer" />
        <button className="btn ghost" onClick={() => screen.current?.sendCtrlAltDel()}>
          Ctrl+Alt+Supr
        </button>
        <button className="btn ghost" onClick={onWindowed} title="Ctrl+Alt+Intro">
          Modo ventana
        </button>
        <button className="btn ghost" onClick={toggleBrowserFullscreen} title="Pantalla completa del navegador">
          ⛶
        </button>
      </div>
    </div>
  );
}
