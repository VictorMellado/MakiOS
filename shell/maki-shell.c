// SPDX-License-Identifier: GPL-3.0-or-later
/*
 * maki-shell — MakiOS desktop shell window.
 *
 * A single fullscreen WebKitGTK view that shows the MakiOS UI served by makid.
 * Meant to run as the only client of a kiosk Wayland compositor (cage).
 *
 *   MAKI_URL     UI address              (default http://127.0.0.1:7878/)
 *   MAKI_SCALE   page zoom, e.g. 1.25    (default 1.0)
 *   MAKI_DEBUG   1 = enable web inspector and context menu
 *   MAKI_WEB_MEMORY_MB  memory WebKit tries to stay under (default 384):
 *                the RAM MakiOS does not use is left for the virtual machines
 *   MAKI_SPLASH  boot animation page (default /usr/share/makios/splash.html)
 *
 * Navigation is locked to the UI origin; anything else is blocked.
 *
 * Boot: the splash (a local page) is shown at once while makid's port is
 * probed every 500 ms. When makid answers and the intro has played, the UI is
 * loaded with #continuar so it keeps the logo on screen without replaying the
 * animation, and fades it out once its data has arrived.
 */

#include <gtk/gtk.h>
#include <stdlib.h>
#include <string.h>
#include <webkit2/webkit2.h>

typedef struct {
    WebKitWebView *view;
    gchar *url;
    gchar *origin;
    gboolean debug;
    gchar *splash;      /* splash page HTML, NULL = plain text fallback */
    gint64 splash_since; /* monotonic µs when the splash was shown */
    gboolean probing;
    GSocketClient *probe;
} Shell;

#define SPLASH_INTRO_US (1900 * G_TIME_SPAN_MILLISECOND)
#define PROBE_INTERVAL_MS 500

static void probe_start(Shell *s);

/* scheme://host[:port] prefix of a URL, used to lock navigation. */
static gchar *origin_of(const gchar *url) {
    const gchar *p = strstr(url, "://");
    if (!p)
        return g_strdup(url);
    p += 3;
    const gchar *end = strchr(p, '/');
    return end ? g_strndup(url, (gsize)(end - url)) : g_strdup(url);
}

static gboolean same_origin(Shell *s, const gchar *uri) {
    gsize n = strlen(s->origin);
    return g_str_has_prefix(uri, s->origin) && (uri[n] == '\0' || uri[n] == '/' || uri[n] == '?' || uri[n] == '#');
}

static void show_splash(Shell *s) {
    s->splash_since = g_get_monotonic_time();
    webkit_web_view_load_html(s->view,
        s->splash ? s->splash
                  : "<html><body style='margin:0;height:100vh;display:grid;place-items:center;"
                    "background:#0f1115;color:#8e93a0;font:15px system-ui,sans-serif'>Iniciando MakiOS…</body></html>",
        "about:blank");
}

static void load_ui(Shell *s) {
    gchar *uri = g_strconcat(s->url, "#continuar", NULL);
    webkit_web_view_load_uri(s->view, uri);
    g_free(uri);
}

static gboolean probe_again(gpointer data) {
    probe_start(data);
    return G_SOURCE_REMOVE;
}

static gboolean load_ui_later(gpointer data) {
    load_ui(data);
    return G_SOURCE_REMOVE;
}

static void on_probe_done(GObject *src, GAsyncResult *res, gpointer data) {
    Shell *s = data;
    GSocketConnection *conn = g_socket_client_connect_to_uri_finish(G_SOCKET_CLIENT(src), res, NULL);
    if (!conn) {
        g_timeout_add(PROBE_INTERVAL_MS, probe_again, s);
        return;
    }
    g_object_unref(conn);
    s->probing = FALSE;
    /* Let the intro finish before switching to the UI. */
    gint64 left = s->splash_since + SPLASH_INTRO_US - g_get_monotonic_time();
    if (left > 0)
        g_timeout_add((guint)(left / G_TIME_SPAN_MILLISECOND), load_ui_later, s);
    else
        load_ui(s);
}

/* Waits (without touching the page) until makid accepts connections. */
static void probe_start(Shell *s) {
    s->probing = TRUE;
    g_socket_client_connect_to_uri_async(s->probe, s->url, 80, NULL, on_probe_done, s);
}

static gboolean on_load_failed(WebKitWebView *view, WebKitLoadEvent ev, gchar *uri, GError *err, gpointer data) {
    (void)view;
    (void)ev;
    Shell *s = data;
    if (g_error_matches(err, WEBKIT_NETWORK_ERROR, WEBKIT_NETWORK_ERROR_CANCELLED))
        return FALSE;
    g_message("no se pudo cargar %s (%s); esperando a makid", uri, err->message);
    /* Show the splash instead of WebKit's error page, once, and wait. */
    if (!s->probing) {
        show_splash(s);
        probe_start(s);
    }
    return TRUE;
}

static gboolean on_decide_policy(WebKitWebView *view, WebKitPolicyDecision *decision, WebKitPolicyDecisionType type,
                                 gpointer data) {
    (void)view;
    Shell *s = data;
    if (type == WEBKIT_POLICY_DECISION_TYPE_NEW_WINDOW_ACTION) {
        webkit_policy_decision_ignore(decision);
        return TRUE;
    }
    if (type != WEBKIT_POLICY_DECISION_TYPE_NAVIGATION_ACTION)
        return FALSE;

    WebKitNavigationAction *action =
        webkit_navigation_policy_decision_get_navigation_action(WEBKIT_NAVIGATION_POLICY_DECISION(decision));
    const gchar *uri = webkit_uri_request_get_uri(webkit_navigation_action_get_request(action));
    if (same_origin(s, uri) || g_str_has_prefix(uri, "about:")) {
        webkit_policy_decision_use(decision);
    } else {
        g_message("navegación bloqueada: %s", uri);
        webkit_policy_decision_ignore(decision);
    }
    return TRUE;
}

static gboolean on_context_menu(WebKitWebView *view, WebKitContextMenu *menu, GdkEvent *event,
                                WebKitHitTestResult *hit, gpointer data) {
    (void)view;
    (void)menu;
    (void)event;
    (void)hit;
    return !((Shell *)data)->debug; /* TRUE = suppress */
}

static gboolean on_web_process_terminated(WebKitWebView *view, WebKitWebProcessTerminationReason reason,
                                          gpointer data) {
    (void)reason;
    (void)data;
    g_warning("el proceso web terminó; recargando");
    webkit_web_view_reload(view);
    return TRUE;
}

/* Grant fullscreen requests from the page (the window is fullscreen anyway). */
static gboolean on_enter_fullscreen(WebKitWebView *view, gpointer data) {
    (void)view;
    (void)data;
    return FALSE;
}

int main(int argc, char **argv) {
    gtk_init(&argc, &argv);

    Shell s = {0};
    const gchar *env_url = g_getenv("MAKI_URL");
    s.url = g_strdup(argc > 1 ? argv[1] : (env_url && *env_url ? env_url : "http://127.0.0.1:7878/"));
    s.origin = origin_of(s.url);
    s.debug = g_strcmp0(g_getenv("MAKI_DEBUG"), "1") == 0;
    const gchar *splash_env = g_getenv("MAKI_SPLASH");
    if (!g_file_get_contents(splash_env && *splash_env ? splash_env : "/usr/share/makios/splash.html", &s.splash,
                             NULL, NULL))
        s.splash = NULL;
    s.probe = g_socket_client_new();
    g_socket_client_set_timeout(s.probe, 2);

    /* Keep WebKit lean: everything MakiOS does not use goes to the VMs. Above
     * the limit WebKit frees caches and collects garbage aggressively. */
    const gchar *mem_env = g_getenv("MAKI_WEB_MEMORY_MB");
    guint mem_mb = mem_env && *mem_env ? (guint)g_ascii_strtoull(mem_env, NULL, 10) : 384;
    WebKitMemoryPressureSettings *mps = webkit_memory_pressure_settings_new();
    webkit_memory_pressure_settings_set_memory_limit(mps, mem_mb ? mem_mb : 384);
    webkit_website_data_manager_set_memory_pressure_settings(mps); /* network process */
    WebKitWebContext *ctx = g_object_new(WEBKIT_TYPE_WEB_CONTEXT, "memory-pressure-settings", mps, NULL);
    webkit_memory_pressure_settings_free(mps);
    /* A single local page: no back/forward or memory caches needed. */
    webkit_web_context_set_cache_model(ctx, WEBKIT_CACHE_MODEL_DOCUMENT_VIEWER);

    WebKitSettings *settings = webkit_settings_new_with_settings(
        "enable-developer-extras", s.debug,
        "enable-write-console-messages-to-stdout", s.debug,
        "enable-back-forward-navigation-gestures", FALSE,
        "enable-javascript", TRUE,
        "enable-webgl", TRUE,
        "javascript-can-open-windows-automatically", FALSE,
        "enable-fullscreen", TRUE,
        NULL);
    webkit_settings_set_hardware_acceleration_policy(settings, WEBKIT_HARDWARE_ACCELERATION_POLICY_ALWAYS);

    s.view = WEBKIT_WEB_VIEW(g_object_new(WEBKIT_TYPE_WEB_VIEW, "web-context", ctx, "settings", settings, NULL));
    const gchar *scale = g_getenv("MAKI_SCALE");
    if (scale && *scale)
        webkit_web_view_set_zoom_level(s.view, g_ascii_strtod(scale, NULL));

    GdkRGBA bg = {0.059, 0.067, 0.082, 1.0};
    webkit_web_view_set_background_color(s.view, &bg);

    g_signal_connect(s.view, "load-failed", G_CALLBACK(on_load_failed), &s);
    g_signal_connect(s.view, "decide-policy", G_CALLBACK(on_decide_policy), &s);
    g_signal_connect(s.view, "context-menu", G_CALLBACK(on_context_menu), &s);
    g_signal_connect(s.view, "web-process-terminated", G_CALLBACK(on_web_process_terminated), &s);
    g_signal_connect(s.view, "enter-fullscreen", G_CALLBACK(on_enter_fullscreen), &s);

    GtkWidget *win = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(win), "MakiOS");
    gtk_window_set_default_size(GTK_WINDOW(win), 1280, 800);
    gtk_container_add(GTK_CONTAINER(win), GTK_WIDGET(s.view));
    g_signal_connect(win, "destroy", G_CALLBACK(gtk_main_quit), NULL);
    gtk_window_fullscreen(GTK_WINDOW(win));
    gtk_widget_show_all(win);

    g_message("maki-shell: %s", s.url);
    show_splash(&s);
    probe_start(&s);
    gtk_widget_grab_focus(GTK_WIDGET(s.view));
    gtk_main();

    g_object_unref(s.probe);
    g_free(s.splash);
    g_free(s.url);
    g_free(s.origin);
    return 0;
}
