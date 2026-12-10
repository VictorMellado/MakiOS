// SPDX-License-Identifier: GPL-3.0-or-later
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, type DisplayMode, type LeavePolicy, type Session, type SessionsView } from "./api";
import { usePoll } from "./hooks";
import { hideSplash } from "./splash";
import { Admin } from "./components/Admin";
import { InstallDialog } from "./components/InstallDialog";
import { MediaDialog } from "./components/MediaDialog";
import { CreateVmDialog } from "./components/CreateVmDialog";
import { FullscreenSession } from "./components/FullscreenSession";
import { Launcher } from "./components/Launcher";
import { SessionWindow, type Geometry } from "./components/SessionWindow";
import { Switcher, type SwitchTarget } from "./components/Switcher";
import { TopPanel, type HomeView } from "./components/TopPanel";

const GEOMETRY_KEY = "makios.windows";

function loadGeometry(): Record<string, Geometry> {
  try {
    return JSON.parse(localStorage.getItem(GEOMETRY_KEY) ?? "{}");
  } catch {
    return {};
  }
}

function defaultGeometry(n: number): Geometry {
  const w = Math.min(1024, window.innerWidth - 80);
  const h = Math.min(680, window.innerHeight - 140);
  return { x: 40 + (n % 5) * 36, y: 20 + (n % 5) * 30, w, h };
}

/** MakiOS desktop shell. */
export default function App() {
  const host = usePoll(api.host, 3000);
  const sv = usePoll(api.sessions, 1500);
  const system = usePoll(api.system, 30000);
  const engine = usePoll(api.resources, 3000);
  const displays = usePoll(api.displays, 10000);
  // The boot splash leaves as soon as makid answers (or clearly fails to).
  useEffect(() => {
    if (sv.data || sv.error) hideSplash();
  }, [sv.data, sv.error]);
  useEffect(() => {
    const t = window.setTimeout(hideSplash, 15000);
    return () => window.clearTimeout(t);
  }, []);
  const [installing, setInstalling] = useState(false);
  const [mediaOpen, setMediaOpen] = useState(false);
  const [view, setView] = useState<HomeView>("launcher");
  const [adminSelected, setAdminSelected] = useState<string | null>(null);
  const [creating, setCreating] = useState(false);
  const [pending, setPending] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [minimized, setMinimized] = useState<Set<string>>(new Set());
  const [zOrder, setZOrder] = useState<string[]>([]);
  const [geometry, setGeometry] = useState<Record<string, Geometry>>(loadGeometry);
  const [switcher, setSwitcher] = useState<{ items: SwitchTarget[]; index: number } | null>(null);
  const [revealBar, setRevealBar] = useState(0);

  const sessions = useMemo(() => sv.data?.sessions ?? [], [sv.data]);
  const active = sv.data?.active ?? null;
  const activeSession = sessions.find((s) => s.uuid === active) ?? null;
  const openSessions = sessions.filter((s) => s.open);
  const fullscreenActive = activeSession?.open && activeSession.display_mode === "fullscreen";

  const fail = (e: unknown) => {
    setToast(e instanceof Error ? e.message : String(e));
    setTimeout(() => setToast(null), 5000);
  };
  const setSessions = sv.setData;
  const apply = useCallback((v: SessionsView) => setSessions(v), [setSessions]);

  // ---- session actions -------------------------------------------------
  const activate = useCallback(
    async (uuid: string) => {
      setPending(uuid);
      setMinimized((m) => {
        const n = new Set(m);
        n.delete(uuid);
        return n;
      });
      setZOrder((z) => [...z.filter((u) => u !== uuid), uuid]);
      try {
        apply(await api.activate(uuid));
      } catch (e) {
        fail(e);
      } finally {
        setPending(null);
      }
    },
    [apply],
  );

  const goHome = useCallback(async () => {
    setView("launcher");
    try {
      apply(await api.home());
    } catch (e) {
      fail(e);
    }
  }, [apply]);

  const closeSession = async (uuid: string) => {
    try {
      apply(await api.closeSession(uuid));
    } catch (e) {
      fail(e);
    }
  };

  const setPrefs = useCallback(
    async (uuid: string, prefs: { display_mode?: DisplayMode; on_leave?: LeavePolicy }) => {
      try {
        apply(await api.updateSession(uuid, prefs));
      } catch (e) {
        fail(e);
      }
    },
    [apply],
  );

  const minimize = (uuid: string) => {
    setMinimized((m) => new Set(m).add(uuid));
    if (uuid === active) goHome();
  };

  const saveGeometry = (uuid: string, g: Geometry) => {
    setGeometry((all) => {
      const next = { ...all, [uuid]: g };
      localStorage.setItem(GEOMETRY_KEY, JSON.stringify(next));
      return next;
    });
  };

  // ---- keyboard shortcuts ---------------------------------------------
  // Captured before noVNC so they work while a VM has the keyboard.
  const stateRef = useRef({ sessions, active, activeSession, switcher });
  stateRef.current = { sessions, active, activeSession, switcher };

  useEffect(() => {
    const switchItems = (): SwitchTarget[] => {
      const { sessions } = stateRef.current;
      const open = sessions.filter((s) => s.open);
      const closed = sessions.filter((s) => !s.open);
      return [null, ...open, ...closed];
    };
    const commit = (sw: { items: SwitchTarget[]; index: number }) => {
      const target = sw.items[sw.index];
      setSwitcher(null);
      if (target === null) goHome();
      else if (target) activate(target.uuid);
    };

    const onKeyDown = (e: KeyboardEvent) => {
      const { sessions, active, activeSession, switcher } = stateRef.current;
      if (switcher && e.key === "Escape") {
        e.preventDefault();
        e.stopPropagation();
        setSwitcher(null);
        return;
      }
      if (!(e.ctrlKey && e.altKey)) return;
      let handled = true;
      if (e.code === "Space") {
        if (switcher) {
          const step = e.shiftKey ? -1 : 1;
          setSwitcher({ ...switcher, index: (switcher.index + step + switcher.items.length) % switcher.items.length });
        } else {
          const items = switchItems();
          const cur = Math.max(0, items.findIndex((it) => (it?.uuid ?? null) === active));
          setSwitcher({ items, index: (cur + 1) % items.length });
        }
      } else if (/^Digit[1-9]$/.test(e.code)) {
        const s = sessions[Number(e.code.slice(5)) - 1];
        if (s) activate(s.uuid);
      } else if (e.code === "Digit0" || e.code === "Home") {
        goHome();
      } else if (e.code === "Enter" && activeSession) {
        setPrefs(activeSession.uuid, {
          display_mode: activeSession.display_mode === "fullscreen" ? "window" : "fullscreen",
        });
      } else if (e.code === "KeyB") {
        setRevealBar((n) => n + 1);
      } else {
        handled = false;
      }
      if (handled) {
        e.preventDefault();
        e.stopPropagation();
      }
    };
    const onKeyUp = (e: KeyboardEvent) => {
      const { switcher } = stateRef.current;
      if (switcher && (e.key === "Control" || e.key === "Alt")) {
        e.preventDefault();
        e.stopPropagation();
        commit(switcher);
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp, true);
    return () => {
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp, true);
    };
  }, [activate, goHome, setPrefs]);

  // ---- rendering -------------------------------------------------------
  const windowSessions = openSessions.filter((s) => s.display_mode === "window" && !minimized.has(s.uuid));
  const zIndexOf = (uuid: string) => {
    const i = zOrder.indexOf(uuid);
    return 10 + (uuid === active ? 100 : i < 0 ? 0 : i);
  };
  const error = host.error ?? sv.error;

  return (
    <div className="shell">
      <TopPanel
        host={host.data}
        view={view}
        onView={(v) => {
          setView(v);
          if (active) goHome();
        }}
        dock={openSessions}
        active={active}
        onActivate={activate}
        onHome={goHome}
        system={system.data}
        perfVm={sessions.find((s) => s.uuid === engine.data?.performance_vm)?.name ?? null}
        onInstall={() => {
          setInstalling(true);
          if (active) goHome();
        }}
      />

      {error && <div className="banner">{error}. Comprueba que makid y libvirtd están en marcha.</div>}

      <main className="desktop" onPointerDown={(e) => e.target === e.currentTarget && active && !fullscreenActive && goHome()}>
        {view === "launcher" ? (
          <Launcher
            sessions={sessions}
            pending={pending}
            onActivate={activate}
            onManage={(uuid) => {
              setAdminSelected(uuid);
              setView("admin");
            }}
            onCreate={() => setCreating(true)}
          />
        ) : (
          <Admin
            host={host.data}
            sessions={sessions}
            engine={engine.data}
            selected={adminSelected}
            onSelect={setAdminSelected}
            onCreate={() => setCreating(true)}
            onMedia={() => setMediaOpen(true)}
            onChanged={sv.refresh}
            onOpen={activate}
            onSessionPrefs={setPrefs}
          />
        )}

        {windowSessions.map((s, i) => (
          <SessionWindow
            key={s.uuid}
            session={s}
            active={s.uuid === active}
            z={zIndexOf(s.uuid)}
            geometry={geometry[s.uuid] ?? defaultGeometry(i)}
            onGeometry={(g) => saveGeometry(s.uuid, g)}
            onFocus={() => s.uuid !== active && activate(s.uuid)}
            onMinimize={() => minimize(s.uuid)}
            onClose={() => closeSession(s.uuid)}
            onFullscreen={() => setPrefs(s.uuid, { display_mode: "fullscreen" })}
          />
        ))}
      </main>

      {openSessions
        .filter((s) => s.display_mode === "fullscreen")
        .map((s: Session) => (
          <FullscreenSession
            key={s.uuid}
            session={s}
            visible={s.uuid === active}
            dock={openSessions}
            revealBar={revealBar}
            area={
              engine.data?.performance?.uuid === s.uuid && s.resources.perf_screen && !engine.data.performance.host_without_gpu
                ? (displays.data?.find((d) => d.name === s.resources.perf_screen) ?? null)
                : null
            }
            onActivate={activate}
            onHome={goHome}
            onWindowed={() => setPrefs(s.uuid, { display_mode: "window" })}
          />
        ))}

      {switcher && (
        <Switcher
          items={switcher.items}
          index={switcher.index}
          onPick={(i) => {
            const t = switcher.items[i];
            setSwitcher(null);
            if (t === null) goHome();
            else if (t) activate(t.uuid);
          }}
        />
      )}

      {creating && (
        <CreateVmDialog
          host={host.data}
          perfActive={engine.data?.performance?.name ?? null}
          onGetMedia={() => setMediaOpen(true)}
          onClose={() => setCreating(false)}
          onCreated={(vm) => {
            setCreating(false);
            setAdminSelected(vm.uuid);
            sv.refresh();
          }}
        />
      )}

      {mediaOpen && <MediaDialog live={!!system.data?.live} onClose={() => setMediaOpen(false)} />}
      {installing && system.data && <InstallDialog system={system.data} onClose={() => setInstalling(false)} />}

      {toast && (
        <div className="toast" role="alert" onClick={() => setToast(null)}>
          {toast}
        </div>
      )}
    </div>
  );
}
