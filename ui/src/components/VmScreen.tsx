// SPDX-License-Identifier: GPL-3.0-or-later
import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import RFB from "@novnc/novnc";
import { api, type VmState } from "../api";

export type ScreenStatus = "connecting" | "connected" | "disconnected" | "offline";

export interface VmScreenHandle {
  sendCtrlAltDel(): void;
  focus(): void;
}

interface Props {
  uuid: string;
  state: VmState;
  /** Whether this screen is the one the user is looking at (keyboard focus). */
  focused: boolean;
  /** Ask the guest to adapt its resolution to the screen size. */
  resizeGuest: boolean;
  onStatus?: (s: ScreenStatus) => void;
}

/**
 * Live screen of a VM through makid's WebSocket→VNC proxy.
 * Stays connected while mounted and reconnects by itself when the VM comes
 * back (e.g. after being restored from disk), so switching sessions is instant.
 */
export const VmScreen = forwardRef<VmScreenHandle, Props>(function VmScreen(
  { uuid, state, focused, resizeGuest, onStatus },
  ref,
) {
  const hostRef = useRef<HTMLDivElement>(null);
  const rfbRef = useRef<RFB | null>(null);
  const [status, setStatus] = useState<ScreenStatus>("connecting");
  const [attempt, setAttempt] = useState(0);
  const live = state === "running" || state === "paused" || state === "stopping";

  useImperativeHandle(ref, () => ({
    sendCtrlAltDel: () => rfbRef.current?.sendCtrlAltDel(),
    focus: () => rfbRef.current?.focus(),
  }));

  useEffect(() => onStatus?.(status), [status, onStatus]);

  useEffect(() => {
    if (!live) {
      setStatus("offline");
      return;
    }
    if (!hostRef.current) return;
    setStatus("connecting");
    let retry: ReturnType<typeof setTimeout> | undefined;
    const rfb = new RFB(hostRef.current, api.consoleUrl(uuid), { wsProtocols: ["binary"] });
    rfb.scaleViewport = true;
    rfb.resizeSession = resizeGuest;
    rfb.background = "#000";
    rfb.addEventListener("connect", () => setStatus("connected"));
    rfb.addEventListener("disconnect", () => {
      setStatus("disconnected");
      // The VNC port changes when QEMU restarts: try again shortly.
      retry = setTimeout(() => setAttempt((a) => a + 1), 2000);
    });
    rfbRef.current = rfb;
    return () => {
      clearTimeout(retry);
      rfbRef.current = null;
      rfb.disconnect();
    };
    // resizeGuest is applied below without reconnecting.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [uuid, attempt, live]);

  useEffect(() => {
    if (rfbRef.current) rfbRef.current.resizeSession = resizeGuest;
  }, [resizeGuest]);

  // noVNC only listens to window resizes; also react to our own layout changes
  // (window dragged bigger, fullscreen layer shown...). Debounced.
  useEffect(() => {
    const el = hostRef.current;
    if (!el) return;
    let t: ReturnType<typeof setTimeout> | undefined;
    const ro = new ResizeObserver(() => {
      clearTimeout(t);
      t = setTimeout(() => window.dispatchEvent(new Event("resize")), 150);
    });
    ro.observe(el);
    return () => {
      clearTimeout(t);
      ro.disconnect();
    };
  }, []);

  useEffect(() => {
    if (focused && status === "connected") rfbRef.current?.focus();
  }, [focused, status]);

  return (
    <div className="vm-screen">
      <div className="vm-screen-canvas" ref={hostRef} />
      {status !== "connected" && (
        <div className="vm-screen-overlay">
          {status === "offline"
            ? "La máquina virtual no está en ejecución"
            : status === "connecting"
              ? "Conectando con la pantalla…"
              : "Pantalla desconectada, reintentando…"}
        </div>
      )}
      {state === "paused" && status === "connected" && <div className="vm-screen-overlay soft">En pausa</div>}
    </div>
  );
});
