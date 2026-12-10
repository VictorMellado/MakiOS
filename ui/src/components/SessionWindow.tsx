// SPDX-License-Identifier: GPL-3.0-or-later
import { useEffect, useRef, useState } from "react";
import { STATE_LABEL, type Session } from "../api";
import { OsIcon } from "./OsIcon";
import { VmScreen, type ScreenStatus, type VmScreenHandle } from "./VmScreen";

/** Small line icons for the window buttons (font glyphs render inconsistently). */
function Icon({ d }: { d: string }) {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden>
      <path d={d} />
    </svg>
  );
}
const ICON = {
  keys: "M2 5h12v7H2zM5 8.5h6",
  minimize: "M3 12h10",
  fullscreen: "M2 6V2h4M10 2h4v4M14 10v4h-4M6 14H2v-4",
  close: "M3.5 3.5l9 9M12.5 3.5l-9 9",
};

export interface Geometry {
  x: number;
  y: number;
  w: number;
  h: number;
}

interface Props {
  session: Session;
  active: boolean;
  z: number;
  geometry: Geometry;
  onGeometry: (g: Geometry) => void;
  onFocus: () => void;
  onMinimize: () => void;
  onClose: () => void;
  onFullscreen: () => void;
}

const MIN_W = 360;
const MIN_H = 240;

/** A VM shown inside a movable, resizable window on the MakiOS desktop. */
export function SessionWindow({ session, active, z, geometry, onGeometry, onFocus, onMinimize, onClose, onFullscreen }: Props) {
  const screen = useRef<VmScreenHandle>(null);
  const [status, setStatus] = useState<ScreenStatus>("connecting");
  const [g, setG] = useState(geometry);
  const drag = useRef<{ mode: "move" | "resize"; sx: number; sy: number; start: Geometry } | null>(null);

  useEffect(() => setG(geometry), [geometry]);

  const begin = (mode: "move" | "resize") => (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    (e.target as HTMLElement).setPointerCapture(e.pointerId);
    drag.current = { mode, sx: e.clientX, sy: e.clientY, start: g };
    onFocus();
  };
  const move = (e: React.PointerEvent) => {
    const d = drag.current;
    if (!d) return;
    const dx = e.clientX - d.sx;
    const dy = e.clientY - d.sy;
    setG(
      d.mode === "move"
        ? { ...d.start, x: Math.max(-d.start.w + 120, d.start.x + dx), y: Math.max(0, d.start.y + dy) }
        : { ...d.start, w: Math.max(MIN_W, d.start.w + dx), h: Math.max(MIN_H, d.start.h + dy) },
    );
  };
  const end = () => {
    if (drag.current) onGeometry(g);
    drag.current = null;
  };

  return (
    <div
      className={`window ${active ? "active" : ""}`}
      style={{ left: g.x, top: g.y, width: g.w, height: g.h, zIndex: z }}
      onPointerDownCapture={() => !active && onFocus()}
    >
      <div className="window-bar" onPointerDown={begin("move")} onPointerMove={move} onPointerUp={end} onDoubleClick={onFullscreen}>
        <OsIcon os={session.os} size={20} />
        <strong>{session.name}</strong>
        <span className={`dot dot-${status === "connected" ? session.state : status}`} />
        <span className="muted small">{STATE_LABEL[session.state]}</span>
        <div className="spacer" />
        <div className="window-buttons" onPointerDown={(e) => e.stopPropagation()}>
          <button className="wbtn" title="Ctrl+Alt+Supr" onClick={() => screen.current?.sendCtrlAltDel()} disabled={status !== "connected"}>
            <Icon d={ICON.keys} />
          </button>
          <button className="wbtn" title="Minimizar" onClick={onMinimize}>
            <Icon d={ICON.minimize} />
          </button>
          <button className="wbtn" title="Pantalla completa (Ctrl+Alt+Intro)" onClick={onFullscreen}>
            <Icon d={ICON.fullscreen} />
          </button>
          <button className="wbtn close" title="Cerrar ventana (la VM sigue como está)" onClick={onClose}>
            <Icon d={ICON.close} />
          </button>
        </div>
      </div>
      <div className="window-body">
        <VmScreen ref={screen} uuid={session.uuid} state={session.state} focused={active} resizeGuest onStatus={setStatus} />
        {!active && <div className="window-shield" />}
      </div>
      <div className="window-resize" onPointerDown={begin("resize")} onPointerMove={move} onPointerUp={end} />
    </div>
  );
}
