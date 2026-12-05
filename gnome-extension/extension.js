import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const LOGIN_WINDOW_MS = 90_000;
const GROUP = 'Desktop Entry';
const KEY_WORKSPACE = 'X-Lnxmaster-Workspace';
const KEY_APP_ID = 'X-Lnxmaster-AppId';
const KEY_WM_CLASSES = 'X-Lnxmaster-WMClasses';

// Module-level state persists across screen lock/unlock within a login session
// and resets on a fresh login (new GNOME Shell process).
let sessionInitialized = false;
let loginDeadlineUs = 0;
let pendingRules = new Map();
const placedWindows = new WeakMap();
const awaitingMap = new Set();

function loadStartupRules() {
    const rules = new Map();
    const autostartPath = GLib.build_filenamev([GLib.get_user_config_dir(), 'autostart']);
    const dir = Gio.File.new_for_path(autostartPath);

    let enumerator;
    try {
        enumerator = dir.enumerate_children(
            'standard::name,standard::type',
            Gio.FileQueryInfoFlags.NONE,
            null
        );
    } catch {
        return rules;
    }

    try {
        let info;
        while ((info = enumerator.next_file(null)) !== null) {
            const name = info.get_name();
            if (!name.endsWith('.desktop'))
                continue;

            const filePath = GLib.build_filenamev([autostartPath, name]);
            const keyFile = new GLib.KeyFile();
            try {
                keyFile.load_from_file(filePath, GLib.KeyFileFlags.NONE);
            } catch {
                continue;
            }

            if (!keyFile.has_group(GROUP))
                continue;
            if (keyFile.has_key(GROUP, 'Hidden') && keyFile.get_boolean(GROUP, 'Hidden'))
                continue;
            if (
                keyFile.has_key(GROUP, 'X-GNOME-Autostart-enabled') &&
                !keyFile.get_boolean(GROUP, 'X-GNOME-Autostart-enabled')
            )
                continue;
            if (!keyFile.has_key(GROUP, KEY_WORKSPACE))
                continue;

            let workspaceNumber = 0;
            try {
                workspaceNumber = keyFile.get_integer(GROUP, KEY_WORKSPACE);
            } catch {
                continue;
            }
            if (workspaceNumber < 1)
                continue;

            let appId = '';
            if (keyFile.has_key(GROUP, KEY_APP_ID)) {
                try {
                    appId = keyFile.get_string(GROUP, KEY_APP_ID).trim();
                } catch {
                    appId = '';
                }
            }

            const wmClasses = new Set();
            if (keyFile.has_key(GROUP, KEY_WM_CLASSES)) {
                try {
                    for (const cls of keyFile.get_string_list(GROUP, KEY_WM_CLASSES)) {
                        const lower = cls.trim().toLowerCase();
                        if (lower)
                            wmClasses.add(lower);
                    }
                } catch {
                    // Ignore malformed WM class lists; desktopId and appId still match.
                }
            }

            rules.set(name, {
                desktopId: name,
                appId,
                wmClasses,
                workspaceIndex: workspaceNumber - 1,
            });
        }
    } finally {
        enumerator.close(null);
    }

    return rules;
}

function isEligibleWindow(win) {
    if (!win)
        return false;
    if (win.get_window_type() !== Meta.WindowType.NORMAL)
        return false;
    if (win.get_transient_for() !== null)
        return false;
    return true;
}

function matchPendingRule(win) {
    if (!isEligibleWindow(win) || pendingRules.size === 0)
        return null;

    const tracker = Shell.WindowTracker.get_default();
    const trackedId = tracker.get_window_app(win)?.get_id() ?? '';
    const sandboxId = typeof win.get_sandboxed_app_id === 'function'
        ? (win.get_sandboxed_app_id() ?? '')
        : '';
    const gtkAppId = typeof win.get_gtk_application_id === 'function'
        ? (win.get_gtk_application_id() ?? '')
        : '';
    const wmClass = (win.get_wm_class?.() ?? '').toLowerCase();
    const wmInstance = (win.get_wm_class_instance?.() ?? '').toLowerCase();

    for (const rule of pendingRules.values()) {
        if (trackedId && trackedId === rule.desktopId)
            return rule;
        if (rule.appId && (sandboxId === rule.appId || gtkAppId === rule.appId))
            return rule;
        if (wmClass && rule.wmClasses.has(wmClass))
            return rule;
        if (wmInstance && rule.wmClasses.has(wmInstance))
            return rule;
    }

    return null;
}

function moveWindowToWorkspace(win, workspaceIndex) {
    const workspaceManager = global.workspace_manager;
    if (workspaceIndex < 0 || workspaceIndex >= workspaceManager.n_workspaces)
        return;

    const target = workspaceManager.get_workspace_by_index(workspaceIndex);
    if (target && win.get_workspace() !== target)
        win.change_workspace(target);
}

export default class LnxmasterStartupExtension extends Extension {
    enable() {
        this._windowCreatedId = 0;
        this._mapId = 0;
        this._timeoutId = 0;

        if (!sessionInitialized) {
            sessionInitialized = true;
            loginDeadlineUs = GLib.get_monotonic_time() + LOGIN_WINDOW_MS * 1000;
            pendingRules = loadStartupRules();

            for (const actor of global.get_window_actors()) {
                const win = actor.meta_window;
                if (!win || placedWindows.has(win))
                    continue;
                const rule = matchPendingRule(win);
                if (!rule)
                    continue;
                moveWindowToWorkspace(win, rule.workspaceIndex);
                placedWindows.set(win, rule.workspaceIndex);
                pendingRules.delete(rule.desktopId);
            }
        }

        const remainingMs = Math.floor((loginDeadlineUs - GLib.get_monotonic_time()) / 1000);
        if (remainingMs <= 0 || (pendingRules.size === 0 && awaitingMap.size === 0)) {
            if (remainingMs <= 0) {
                pendingRules.clear();
                awaitingMap.clear();
            }
            return;
        }

        this._windowCreatedId = global.display.connect('window-created', (_display, win) => {
            this._onWindowCreated(win);
        });
        this._mapId = global.window_manager.connect('map', (_wm, actor) => {
            this._onWindowMapped(actor?.meta_window);
        });
        this._timeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, remainingMs, () => {
            this._timeoutId = 0;
            pendingRules.clear();
            awaitingMap.clear();
            this._stopWatching();
            return GLib.SOURCE_REMOVE;
        });
    }

    disable() {
        this._stopWatching();
    }

    _withinLoginWindow() {
        return GLib.get_monotonic_time() < loginDeadlineUs;
    }

    _onWindowCreated(win) {
        if (!this._withinLoginWindow()) {
            pendingRules.clear();
            awaitingMap.clear();
            this._stopWatching();
            return;
        }

        const rule = matchPendingRule(win);
        if (!rule)
            return;

        moveWindowToWorkspace(win, rule.workspaceIndex);
        placedWindows.set(win, rule.workspaceIndex);
        awaitingMap.add(win);
        pendingRules.delete(rule.desktopId);
    }

    _onWindowMapped(win) {
        if (!win)
            return;

        if (placedWindows.has(win)) {
            moveWindowToWorkspace(win, placedWindows.get(win));
            awaitingMap.delete(win);
            this._maybeFinish();
            return;
        }

        if (!this._withinLoginWindow()) {
            pendingRules.clear();
            awaitingMap.clear();
            this._stopWatching();
            return;
        }

        const rule = matchPendingRule(win);
        if (!rule)
            return;

        moveWindowToWorkspace(win, rule.workspaceIndex);
        placedWindows.set(win, rule.workspaceIndex);
        pendingRules.delete(rule.desktopId);
        this._maybeFinish();
    }

    _maybeFinish() {
        if (pendingRules.size === 0 && awaitingMap.size === 0)
            this._stopWatching();
    }

    _stopWatching() {
        if (this._windowCreatedId) {
            global.display.disconnect(this._windowCreatedId);
            this._windowCreatedId = 0;
        }
        if (this._mapId) {
            global.window_manager.disconnect(this._mapId);
            this._mapId = 0;
        }
        if (this._timeoutId) {
            GLib.Source.remove(this._timeoutId);
            this._timeoutId = 0;
        }
    }
}
